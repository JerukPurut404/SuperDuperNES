//! The audio processing unit: the SPC700 with its 64 KB of audio RAM, the four
//! CPU ports, the $F0-$FF I/O page, the three timers, the IPL boot ROM, and the
//! S-DSP.
//!
//! Timing: the SPC700 runs whole instructions. `catch_up` runs them until the
//! SPC has reached the master-clock time it is owed. The last instruction can
//! run past that time by up to MAX_INSTRUCTION_CYCLES - 1 cycles. The extra
//! cycles are kept, so the next catch-up runs that much less.
//!
//! Timers: `advance_ran` moves the SPC cycle count forward and ticks each timer
//! for every period boundary crossed. The timers also run while the SPC is
//! halted.
//! ASSUMPTION: a timer change made by an instruction takes effect when that
//! instruction ends.
//!
//! DSP: `advance_ran` also runs one DSP output sample for each 32-cycle boundary
//! crossed. ASSUMPTION: the sample phase starts at SPC cycle 0 at power-on.
//!
//! Halts: SLEEP and STOP halt the SPC700 until reset. Time keeps passing, but
//! no instruction runs.
//!
//! Boot: while $F1 bit 7 is set (it is at power-on), reads of $FFC0-$FFFF
//! return the IPL boot ROM in `ipl.rs`, our own routine. Writes there always
//! go to ARAM, and clearing bit 7 shows that RAM. The reset vector at $FFFE is
//! read through the overlay, so the SPC700 starts at $FFC0.

pub mod clock;
pub mod dsp;
pub mod ipl;
pub mod spc700;
pub mod timers;

use crate::state::{StateError, StateReader, StateWriter};
use clock::SpcClock;
use dsp::Dsp;
use ipl::{IPL_BASE, IPL_ROM};
use spc700::{Spc700, SpcBus};
use timers::{Timer, PERIODS};

/// CPU-side port addresses.
pub const APU_FIRST: u16 = 0x2140;
pub const APU_LAST: u16 = 0x2143;

pub const ARAM_SIZE: usize = 0x1_0000;

/// The S-DSP makes one stereo sample every 32 SPC700 cycles (768 clocks at
/// 3.072 MHz, per Anomie's S-DSP doc).
const DSP_SAMPLE_PERIOD: u64 = 32;

/// The longest SPC700 instruction in the reference tables is DIV, at 12 cycles.
pub const MAX_INSTRUCTION_CYCLES: u64 = 12;

/// SPC700-side addresses.
const TEST: u16 = 0x00F0;
const CONTROL: u16 = 0x00F1;
const DSP_ADDR: u16 = 0x00F2;
const DSP_DATA: u16 = 0x00F3;
const SPC_PORT_FIRST: u16 = 0x00F4;
const SPC_PORT_LAST: u16 = 0x00F7;
const AUX_FIRST: u16 = 0x00F8;
const AUX_LAST: u16 = 0x00F9;
const DIVIDER_FIRST: u16 = 0x00FA;
const DIVIDER_LAST: u16 = 0x00FC;
const OUTPUT_FIRST: u16 = 0x00FD;
const OUTPUT_LAST: u16 = 0x00FF;

/// Power-on values, from the reference.
const TEST_POWER_ON: u8 = 0x0A;
const CONTROL_POWER_ON: u8 = 0xB0;

/// $F1 bit 4 clears the CPU-to-SPC latches for $F4 and $F5.
const CONTROL_CLEAR_PORTS_01: u8 = 0x10;
/// $F1 bit 5 clears the CPU-to-SPC latches for $F6 and $F7.
const CONTROL_CLEAR_PORTS_23: u8 = 0x20;
/// $F1 bit 7 maps the IPL boot ROM over $FFC0-$FFFF.
const CONTROL_IPL: u8 = 0x80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apu {
    clock: SpcClock,
    /// SPC cycles advanced so far: executed instructions plus halted time.
    ran: u64,
    cpu: Spc700,
    aram: Vec<u8>,
    /// Written by the CPU at $2140-$2143; read by the SPC700 at $F4-$F7.
    cpu_to_spc: [u8; 4],
    /// Written by the SPC700 at $F4-$F7; read by the CPU at $2140-$2143.
    spc_to_cpu: [u8; 4],
    /// $F0. Stored only: the reference says software should never change it.
    test: u8,
    /// $F1. Bits 0-2 switch the timers; bits 4-5 clear the input latches;
    /// bit 7 maps the IPL boot ROM.
    control: u8,
    /// $F8-$F9. Plain storage in the SNES.
    aux: [u8; 2],
    /// Timers 0, 1 and 2. Their dividers are $FA-$FC and their outputs $FD-$FF.
    timers: [Timer; 3],
    /// $F2: the DSP register number.
    dsp_addr: u8,
    /// The S-DSP: register file, voices, noise and output. Reached through $F3.
    dsp: Dsp,
}

impl Apu {
    /// Power-on state with the clock at master time 0.
    pub fn new() -> Self {
        Self::starting_at(0)
    }

    /// Power-on state with the clock starting at master time `master`.
    /// Used after a ROM load, so the APU does not run for time before the load.
    pub fn starting_at(master: u64) -> Self {
        let mut apu = Self {
            clock: SpcClock::starting_at(master),
            ran: 0,
            cpu: Spc700::default(),
            // Allocated once. The hot path never allocates.
            aram: vec![0; ARAM_SIZE],
            // ASSUMPTION: the ports, dividers and outputs power on as zero.
            // TEST and CONTROL power on at their reference values. The DSP
            // powers on as `Dsp::default` describes.
            cpu_to_spc: [0; 4],
            spc_to_cpu: [0; 4],
            test: TEST_POWER_ON,
            control: CONTROL_POWER_ON,
            aux: [0; 2],
            timers: [Timer::default(); 3],
            dsp_addr: 0,
            dsp: Dsp::default(),
        };
        // The reset vector is read through the bus, which is `apu` itself. So
        // reset a separate CPU, then move it in. CONTROL powers on with bit 7
        // set, so the vector comes from the IPL ROM and the SPC starts at $FFC0.
        let mut cpu = Spc700::default();
        cpu.reset(&mut apu);
        apu.cpu = cpu;
        apu
    }

    /// Brings the SPC700 up to master time `master`, running whole
    /// instructions. Earlier times do nothing.
    pub fn catch_up(&mut self, master: u64) {
        self.clock.advance_to(master);
        let owed = self.clock.cycles();
        // Rust does not allow `self.cpu` and `self` to be borrowed mutably at
        // the same time, so the CPU is moved out while it runs.
        let mut cpu = std::mem::take(&mut self.cpu);
        while self.ran < owed && !cpu.halted {
            let cycles = cpu.step(self);
            let to = self.ran + u64::from(cycles);
            self.advance_ran(to);
        }
        // Halted: the rest of the owed time passes with no instruction.
        if cpu.halted {
            self.advance_ran(owed);
        }
        self.cpu = cpu;
    }

    /// Moves the SPC cycle count forward to `to`, ticking the timers and
    /// running DSP samples across the gap. Earlier values do nothing.
    fn advance_ran(&mut self, to: u64) {
        if to > self.ran {
            let from = self.ran;
            self.ran = to;
            self.tick_timers(from, to);
            self.run_dsp(from, to);
        }
    }

    /// Ticks each timer once for every period boundary between `from` and `to`.
    fn tick_timers(&mut self, from: u64, to: u64) {
        for (timer, period) in self.timers.iter_mut().zip(PERIODS.iter().copied()) {
            let boundaries = to / period - from / period;
            for _ in 0..boundaries {
                timer.tick();
            }
        }
    }

    /// Runs one DSP output sample for each 32-cycle boundary between `from`
    /// and `to`. The disjoint field borrows (`self.dsp` mutably, `self.aram`
    /// immutably) are allowed because the fields are named directly.
    fn run_dsp(&mut self, from: u64, to: u64) {
        let samples = to / DSP_SAMPLE_PERIOD - from / DSP_SAMPLE_PERIOD;
        for _ in 0..samples {
            self.dsp.run_sample(&mut self.aram);
        }
    }

    /// Drains the stereo output queued so far, as planar bytes.
    pub fn take_audio(&mut self) -> Vec<u8> {
        self.dsp.take_audio()
    }

    /// Frames dropped because the frontend did not drain the queue in time.
    pub fn audio_dropped(&self) -> u64 {
        self.dsp.audio_dropped()
    }

    /// SPC700 cycles advanced so far: whole instructions run, plus time spent
    /// halted. After a catch-up it is at least the owed time, and less than
    /// MAX_INSTRUCTION_CYCLES past it.
    pub fn spc_cycles(&self) -> u64 {
        self.ran
    }
    /// SPC700 registers as of the last catch-up. Debugging only: changes nothing.
    pub fn spc_registers(&self) -> &Spc700 {
        &self.cpu
    }

    /// CPU read of port `index` (0 to 3, the offset from $2140).
    /// Catches the SPC700 up to `now` first.
    pub fn cpu_read(&mut self, index: usize, now: u64) -> u8 {
        self.catch_up(now);
        self.spc_to_cpu[index]
    }

    /// CPU write of port `index` (0 to 3). Catches the SPC700 up to `now` first,
    /// so the SPC sees the value only from this moment on.
    pub fn cpu_write(&mut self, index: usize, value: u8, now: u64) {
        self.catch_up(now);
        self.cpu_to_spc[index] = value;
    }

    /// Side-effect-free read of what the CPU would see on port `index`.
    /// Does not catch up, so it can lag the SPC until the next catch-up.
    pub fn peek_cpu(&self, index: usize) -> u8 {
        self.spc_to_cpu[index]
    }

    /// True while $F1 bit 7 maps the IPL ROM over $FFC0-$FFFF.
    fn ipl_mapped(&self) -> bool {
        (self.control & CONTROL_IPL) != 0
    }

    /// Side-effect-free read of ARAM, the $F0-$FF page, or the IPL ROM. A timer
    /// output is returned without being cleared; the SPC700's own reads clear
    /// it (see `SpcBus::read`).
    pub fn spc_read(&self, addr: u16) -> u8 {
        match addr {
            SPC_PORT_FIRST..=SPC_PORT_LAST => self.cpu_to_spc[usize::from(addr - SPC_PORT_FIRST)],
            DSP_ADDR => self.dsp_addr,
            DSP_DATA => self.dsp.read(self.dsp_addr),
            TEST => self.test,
            CONTROL => self.control,
            AUX_FIRST..=AUX_LAST => self.aux[usize::from(addr - AUX_FIRST)],
            DIVIDER_FIRST..=DIVIDER_LAST => {
                self.timers[usize::from(addr - DIVIDER_FIRST)].divider()
            }
            OUTPUT_FIRST..=OUTPUT_LAST => self.timers[usize::from(addr - OUTPUT_FIRST)].output(),
            // The guard sends unmapped reads on to the ARAM arm below.
            IPL_BASE..=u16::MAX if self.ipl_mapped() => IPL_ROM[usize::from(addr - IPL_BASE)],
            _ => self.aram[usize::from(addr)],
        }
    }

    /// SPC700-side write of ARAM or the $F0-$FF page. Writes to $FFC0-$FFFF
    /// reach ARAM whether or not the IPL ROM is mapped.
    pub fn spc_write(&mut self, addr: u16, value: u8) {
        match addr {
            SPC_PORT_FIRST..=SPC_PORT_LAST => {
                self.spc_to_cpu[usize::from(addr - SPC_PORT_FIRST)] = value;
            }
            DSP_ADDR => self.dsp_addr = value,
            DSP_DATA => self.dsp.write(self.dsp_addr, value),
            TEST => self.test = value,
            CONTROL => self.write_control(value),
            AUX_FIRST..=AUX_LAST => self.aux[usize::from(addr - AUX_FIRST)] = value,
            DIVIDER_FIRST..=DIVIDER_LAST => {
                self.timers[usize::from(addr - DIVIDER_FIRST)].set_divider(value);
            }
            // The timer outputs are read-only. ASSUMPTION: writes are ignored.
            OUTPUT_FIRST..=OUTPUT_LAST => {}
            _ => self.aram[usize::from(addr)] = value,
        }
    }

    /// $F1: bits 0-2 switch the timers on or off. Bits 4 and 5 clear the
    /// CPU-to-SPC latches. Bit 7 maps the IPL ROM; `spc_read` checks it.
    fn write_control(&mut self, value: u8) {
        self.control = value;
        for (index, timer) in self.timers.iter_mut().enumerate() {
            let mask = 1u8 << index;
            timer.enable((value & mask) != 0);
        }
        if (value & CONTROL_CLEAR_PORTS_01) != 0 {
            self.cpu_to_spc[0] = 0;
            self.cpu_to_spc[1] = 0;
        }
        if (value & CONTROL_CLEAR_PORTS_23) != 0 {
            self.cpu_to_spc[2] = 0;
            self.cpu_to_spc[3] = 0;
        }
    }

    pub fn save(&self, out: &mut StateWriter) {
        out.put_u64(self.clock.synced_to());
        out.put_u64(self.clock.remainder());
        out.put_u64(self.clock.cycles());
        out.put_u64(self.ran);
        out.put_u8(self.cpu.a);
        out.put_u8(self.cpu.x);
        out.put_u8(self.cpu.y);
        out.put_u8(self.cpu.sp);
        out.put_u16(self.cpu.pc);
        out.put_u8(self.cpu.psw);
        out.put_bool(self.cpu.halted);
        out.put_bytes(&self.cpu_to_spc);
        out.put_bytes(&self.spc_to_cpu);
        out.put_u8(self.test);
        out.put_u8(self.control);
        out.put_bytes(&self.aux);
        for timer in &self.timers {
            timer.save(out);
        }
        out.put_u8(self.dsp_addr);
        self.dsp.save(out);
        out.put_bytes(&self.aram);
    }

    pub fn parse(input: &mut StateReader) -> Result<Self, StateError> {
        let synced_to = input.get_u64()?;
        let remainder = input.get_u64()?;
        let cycles = input.get_u64()?;
        let clock = SpcClock::restore(synced_to, remainder, cycles).ok_or(StateError::BadValue)?;
        let ran = input.get_u64()?;
        let a = input.get_u8()?;
        let x = input.get_u8()?;
        let y = input.get_u8()?;
        let sp = input.get_u8()?;
        let pc = input.get_u16()?;
        let psw = input.get_u8()?;
        let halted = input.get_bool()?;
        let cpu = Spc700 {
            a,
            x,
            y,
            sp,
            pc,
            psw,
            halted,
        };
        let mut cpu_to_spc = [0u8; 4];
        cpu_to_spc.copy_from_slice(&input.get_bytes(4)?);
        let mut spc_to_cpu = [0u8; 4];
        spc_to_cpu.copy_from_slice(&input.get_bytes(4)?);
        let test = input.get_u8()?;
        let control = input.get_u8()?;
        let mut aux = [0u8; 2];
        aux.copy_from_slice(&input.get_bytes(2)?);
        let timers = [
            Timer::parse(input)?,
            Timer::parse(input)?,
            Timer::parse(input)?,
        ];
        let dsp_addr = input.get_u8()?;
        let dsp = Dsp::parse(input)?;
        let aram = input.get_bytes(ARAM_SIZE)?;
        Ok(Self {
            clock,
            ran,
            cpu,
            aram,
            cpu_to_spc,
            spc_to_cpu,
            test,
            control,
            aux,
            timers,
            dsp_addr,
            dsp,
        })
    }
}

impl SpcBus for Apu {
    fn read(&mut self, addr: u16) -> u8 {
        match addr {
            // Reading a timer output clears it. This is the SPC700's read path;
            // `spc_read` is the side-effect-free one.
            OUTPUT_FIRST..=OUTPUT_LAST => {
                self.timers[usize::from(addr - OUTPUT_FIRST)].take_output()
            }
            _ => self.spc_read(addr),
        }
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.spc_write(addr, value);
    }
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Bus;
    use crate::frame::{LINES_PER_FRAME, LINE_CLOCKS};
    use crate::machine::Machine;
    use clock::{MASTER_DENOMINATOR, SPC_NUMERATOR};

    #[test]
    fn spc_ram_is_64k_and_reads_back() {
        let mut apu = Apu::new();
        apu.spc_write(0x0200, 0x12);
        apu.spc_write(0xFEFF, 0x34);
        assert_eq!(apu.spc_read(0x0200), 0x12);
        assert_eq!(apu.spc_read(0xFEFF), 0x34);
        assert_eq!(apu.spc_read(0x0201), 0);
    }

    #[test]
    fn cpu_writes_appear_on_the_spc_ports() {
        let mut bus = Bus::new();
        let values: [u8; 4] = [0x11, 0x22, 0x33, 0x44];
        for (i, &v) in values.iter().enumerate() {
            bus.write(0x00_2140 + i as u32, v);
        }
        for (i, &v) in values.iter().enumerate() {
            assert_eq!(bus.apu.spc_read(0x00F4 + i as u16), v);
        }
    }

    #[test]
    fn spc_writes_appear_on_the_cpu_ports() {
        let mut bus = Bus::new();
        for i in 0..4u16 {
            bus.apu.spc_write(0x00F4 + i, 0x50 + i as u8);
        }
        for i in 0..4u32 {
            assert_eq!(bus.read(0x00_2140 + i), 0x50 + i as u8);
        }
    }

    #[test]
    fn each_direction_keeps_its_own_latch() {
        let mut bus = Bus::new();
        bus.write(0x00_2140, 0x11);
        assert_eq!(bus.apu.spc_read(0x00F4), 0x11);
        assert_eq!(bus.read(0x00_2140), 0); // the SPC has not answered
        bus.apu.spc_write(0x00F4, 0x99);
        assert_eq!(bus.apu.spc_read(0x00F4), 0x11); // SPC still sees the CPU's byte
        assert_eq!(bus.read(0x00_2140), 0x99);
    }

    #[test]
    fn dsp_ports_index_the_register_file() {
        let mut apu = Apu::new();
        apu.spc_write(0x00F2, 0x0C); // MVOLL
        apu.spc_write(0x00F3, 0x40);
        assert_eq!(apu.spc_read(0x00F2), 0x0C);
        assert_eq!(apu.spc_read(0x00F3), 0x40);
        // $8C mirrors $0C. Writes there are dropped, so the value stays.
        apu.spc_write(0x00F2, 0x8C);
        assert_eq!(apu.spc_read(0x00F3), 0x40);
    }

    #[test]
    fn ports_start_at_zero_and_load_rom_clears_them() {
        let mut bus = Bus::new();
        assert_eq!(bus.peek(0x00_2140), 0); // ASSUMPTION: power-on reads zero
        bus.write(0x00_2141, 0x7B);
        bus.apu.spc_write(0x00F5, 0x3C);
        bus.load_rom(&[0u8; 0x8000]);
        assert_eq!(bus.apu.spc_read(0x00F5), 0);
        assert_eq!(bus.peek(0x00_2141), 0);
    }

    #[test]
    fn test_and_control_power_on_to_their_reference_values() {
        let apu = Apu::new();
        assert_eq!(apu.spc_read(0x00F0), 0x0A);
        assert_eq!(apu.spc_read(0x00F1), 0xB0);
        assert_eq!(apu.spc_read(0x00FA), 0x00);
        assert_eq!(apu.spc_read(0x00FD), 0x00);
    }

    #[test]
    fn write_only_and_ram_like_ports_read_back_the_last_write() {
        let mut apu = Apu::new();
        apu.spc_write(0x00F0, 0x12);
        apu.spc_write(0x00F8, 0x34);
        apu.spc_write(0x00F9, 0x56);
        apu.spc_write(0x00FB, 0x78);
        assert_eq!(apu.spc_read(0x00F0), 0x12);
        assert_eq!(apu.spc_read(0x00F8), 0x34);
        assert_eq!(apu.spc_read(0x00F9), 0x56);
        assert_eq!(apu.spc_read(0x00FB), 0x78);
    }

    #[test]
    fn control_bits_four_and_five_clear_the_cpu_latches() {
        let mut apu = Apu::new();
        apu.cpu_to_spc = [1, 2, 3, 4];
        apu.spc_write(0x00F1, 0x10);
        assert_eq!(apu.cpu_to_spc, [0, 0, 3, 4]);
        apu.spc_write(0x00F1, 0x20);
        assert_eq!(apu.cpu_to_spc, [0, 0, 0, 0]);
    }

    #[test]
    fn reset_starts_the_spc_at_the_ipl_routine() {
        let apu = Apu::new();
        assert_eq!(apu.cpu.pc, IPL_BASE);
        assert_eq!(apu.cpu.pc, 0xFFC0);
    }

    #[test]
    fn ipl_covers_the_top_64_bytes_while_control_bit_7_is_set() {
        let mut apu = Apu::new();
        apu.spc_write(0xFFBF, 0x5A);
        assert_eq!(apu.spc_read(0xFFBF), 0x5A); // just below: plain RAM
        assert_eq!(apu.spc_read(0xFFC0), IPL_ROM[0]);
        assert_eq!(apu.spc_read(0xFFFE), 0xC0); // reset vector, low byte
        assert_eq!(apu.spc_read(0xFFFF), 0xFF);
        // The SPC700's own read path sees the ROM too.
        assert_eq!(apu.read(0xFFC0), IPL_ROM[0]);
    }

    #[test]
    fn writes_under_the_ipl_go_to_ram_and_show_when_bit_7_clears() {
        let mut apu = Apu::new();
        apu.spc_write(0xFFC0, 0x99);
        apu.spc_write(0xFFFF, 0x77);
        assert_eq!(apu.spc_read(0xFFC0), IPL_ROM[0]); // still the ROM
        apu.spc_write(0x00F1, 0x00); // unmap
        assert_eq!(apu.spc_read(0xFFC0), 0x99);
        assert_eq!(apu.spc_read(0xFFFF), 0x77);
        assert_eq!(apu.read(0xFFC0), 0x99);
    }

    #[test]
    fn setting_bit_7_again_maps_the_ipl_back() {
        let mut apu = Apu::new();
        apu.spc_write(0xFFC0, 0x99);
        apu.spc_write(0x00F1, 0x00);
        assert_eq!(apu.spc_read(0xFFC0), 0x99);
        apu.spc_write(0x00F1, 0x80);
        assert_eq!(apu.spc_read(0xFFC0), IPL_ROM[0]);
    }

    #[test]
    fn timer_zero_counts_every_128_spc_cycles() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000; // run zeroed RAM (NOPs), not the IPL
        apu.spc_write(0x00F1, 0x01); // enable T0
        apu.spc_write(0x00FA, 0x01); // divide by 1
        apu.catch_up(8056); // 384 SPC cycles: 192 NOPs from $0000
        assert_eq!(apu.spc_cycles(), 384);
        assert_eq!(apu.spc_read(0x00FD), 3);
    }

    #[test]
    fn timer_two_ticks_every_16_cycles_and_its_output_wraps() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x00F1, 0x04); // enable T2
        apu.spc_write(0x00FC, 0x01); // divide by 1
        apu.catch_up(8056); // 192 NOPs from $0000
        assert_eq!(apu.spc_cycles(), 384);
        assert_eq!(apu.spc_read(0x00FF), 8); // 24 ticks, four bits
    }

    #[test]
    fn timer_output_clears_on_an_spc_bus_read() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x00F1, 0x01);
        apu.spc_write(0x00FA, 0x01);
        apu.catch_up(8056);
        assert_eq!(apu.read(0x00FD), 3); // SPC read: clears
        assert_eq!(apu.spc_read(0x00FD), 0);
    }

    #[test]
    fn disabling_a_timer_zeroes_its_output() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x00F1, 0x01);
        apu.spc_write(0x00FA, 0x01);
        apu.catch_up(8056);
        assert_eq!(apu.spc_read(0x00FD), 3);
        apu.spc_write(0x00F1, 0x00);
        assert_eq!(apu.spc_read(0x00FD), 0);
    }

    #[test]
    fn a_store_to_the_timer_output_clears_it_through_its_dummy_read() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x00F1, 0x01);
        apu.spc_write(0x00FA, 0x01);
        apu.catch_up(8056);
        assert_eq!(apu.spc_read(0x00FD), 3);
        // MOV $FD,A at $0300. The write itself is ignored; the dummy read clears.
        apu.spc_write(0x0300, 0xC4);
        apu.spc_write(0x0301, 0xFD);
        apu.cpu.pc = 0x0300;
        apu.cpu.a = 0x00;
        apu.catch_up(9056);
        assert_eq!(apu.spc_read(0x00FD), 0);
    }

    #[test]
    fn halted_time_still_ticks_the_timers() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x0000, 0xEF); // SLEEP
        apu.spc_write(0x00F1, 0x04); // enable T2
        apu.spc_write(0x00FC, 0x01); // divide by 1
        apu.catch_up(8056);
        assert!(apu.cpu.halted);
        assert_eq!(apu.spc_cycles(), 384);
        assert_eq!(apu.spc_read(0x00FF), 8);
    }

    #[test]
    fn timers_and_control_survive_a_save_state() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x00F1, 0x05); // T0 and T2
        apu.spc_write(0x00FA, 0x03);
        apu.spc_write(0x00FC, 0x07);
        apu.catch_up(8056);
        let mut out = StateWriter::new();
        apu.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let restored = Apu::parse(&mut input).expect("parse should succeed");
        assert_eq!(restored, apu);
        assert_eq!(restored.spc_read(0x00F1), 0x05);
    }

    #[test]
    fn cpu_port_access_catches_the_clock_up() {
        let mut m = Machine::new();
        m.idle(100_000);
        assert_eq!(m.bus.apu.spc_cycles(), 0);
        let _ = m.bus.read(0x00_2140);
        let owed = m.clock() * SPC_NUMERATOR / MASTER_DENOMINATOR;
        let ran = m.bus.apu.spc_cycles();
        assert!(
            (owed..owed + MAX_INSTRUCTION_CYCLES).contains(&ran),
            "ran {ran}, owed {owed}"
        );
    }

    #[test]
    fn one_frame_runs_about_17038_spc_cycles() {
        let mut m = Machine::new();
        m.start_video();
        let frame = u64::from(LINES_PER_FRAME) * LINE_CLOCKS;
        m.idle(frame + 1);
        let owed = 17_038;
        let ran = m.bus.apu.spc_cycles();
        assert!(
            (owed..owed + MAX_INSTRUCTION_CYCLES).contains(&ran),
            "ran {ran}, owed {owed}"
        );
    }

    #[test]
    fn apu_state_survives_a_save_state() {
        let mut a = Machine::new();
        a.bus.write(0x00_2140, 0x33);
        a.bus.apu.spc_write(0x00F5, 0x44);
        a.bus.apu.spc_write(0x0300, 0x55);
        a.idle(5_000);
        let blob = a.save_state();
        let mut b = Machine::new();
        b.load_state(&blob).expect("load should succeed");
        assert_eq!(b.bus.apu.spc_read(0x00F4), 0x33);
        assert_eq!(b.bus.peek(0x00_2141), 0x44);
        assert_eq!(b.bus.apu.spc_read(0x0300), 0x55);
        assert_eq!(b.bus.apu.spc_cycles(), a.bus.apu.spc_cycles());
        assert_eq!(b.save_state(), blob);
    }

    #[test]
    fn spc_runs_whole_instructions_from_0000() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        // 1000 master clocks is 47.7 SPC cycles. NOPs take 2 cycles each, so
        // the SPC stops at 48 after 24 NOPs, and PC is $0018.
        apu.catch_up(1000);
        assert_eq!(apu.spc_cycles(), 48);
        assert_eq!(apu.cpu.pc, 0x0018);
    }

    #[test]
    fn an_instruction_can_overshoot_and_the_overshoot_is_kept() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x0000, 0x9E); // DIV YA,X: 12 cycles
        apu.cpu.x = 1; // YA = 0, so the quotient is 0 and nothing else changes
        apu.catch_up(21); // owed 1 SPC cycle: DIV runs in full
        assert_eq!(apu.spc_cycles(), 12);
        apu.catch_up(252); // owed 12: the overshoot already covers it
        assert_eq!(apu.spc_cycles(), 12);
        apu.catch_up(273); // owed 13: one NOP (2 cycles) runs
        assert_eq!(apu.spc_cycles(), 14);
    }

    #[test]
    fn sleep_halts_the_spc_and_time_keeps_passing() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x0000, 0xEF); // SLEEP
        apu.spc_write(0x0001, 0xE8); // MOV A,#$55: must not run
        apu.spc_write(0x0002, 0x55);
        apu.catch_up(1000);
        assert!(apu.cpu.halted);
        assert_eq!((apu.cpu.pc, apu.cpu.a), (0x0001, 0x00));
        assert_eq!(apu.spc_cycles(), 47);
        apu.catch_up(5000); // owed 238: time passes, nothing runs
        assert_eq!(apu.spc_cycles(), 238);
        assert_eq!((apu.cpu.pc, apu.cpu.a), (0x0001, 0x00));
    }

    #[test]
    fn halt_and_registers_survive_a_save_state() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        apu.spc_write(0x0000, 0xEF); // SLEEP
        apu.catch_up(1000);
        apu.cpu.a = 0x5A;
        let mut out = StateWriter::new();
        apu.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let restored = Apu::parse(&mut input).expect("parse should succeed");
        assert_eq!(restored, apu);
        assert!(restored.cpu.halted);
    }

    /// Writes one DSP register through the SPC700's $F2/$F3 ports.
    fn dsp_write(apu: &mut Apu, reg: u8, value: u8) {
        apu.spc_write(0x00F2, reg);
        apu.spc_write(0x00F3, value);
    }

    /// Reads one DSP register through the SPC700's $F2/$F3 ports.
    fn dsp_read(apu: &mut Apu, reg: u8) -> u8 {
        apu.spc_write(0x00F2, reg);
        apu.spc_read(0x00F3)
    }

    #[test]
    fn dsp_registers_drive_a_voice_through_the_spc_ports() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000; // zeroed RAM runs as NOPs

        // Directory at $2000 (DIR = $20): SRCN 0 starts and loops at $4000.
        apu.spc_write(0x2000, 0x00);
        apu.spc_write(0x2001, 0x40);
        apu.spc_write(0x2002, 0x00);
        apu.spc_write(0x2003, 0x40);
        // One looping, ending block of +7 nibbles at shift 11.
        apu.spc_write(0x4000, 0xB3);
        for addr in 0x4001..=0x4008 {
            apu.spc_write(addr, 0x77);
        }

        dsp_write(&mut apu, 0x6C, 0x00); // out of reset, unmuted
        dsp_write(&mut apu, 0x5D, 0x20); // DIR
        dsp_write(&mut apu, 0x0C, 0x7F); // MVOLL
        dsp_write(&mut apu, 0x1C, 0x7F); // MVOLR
        dsp_write(&mut apu, 0x00, 0x7F); // V0 VOLL
        dsp_write(&mut apu, 0x01, 0x7F); // V0 VOLR
        dsp_write(&mut apu, 0x03, 0x10); // V0 PITCHH: pitch $1000
        dsp_write(&mut apu, 0x07, 0x7F); // V0 GAIN: direct level $7F0
        dsp_write(&mut apu, 0x4C, 0x01); // KON voice 0

        apu.catch_up(20_000);

        assert_eq!(dsp_read(&mut apu, 0x08), 0x7F); // ENVX
        assert_eq!(dsp_read(&mut apu, 0x7C) & 0x01, 0x01); // ENDX
        let outx = dsp_read(&mut apu, 0x09); // OUTX
        assert!(outx > 0 && outx < 0x80, "outx {outx:#x}");
    }

    #[test]
    fn dsp_samples_run_every_32_spc_cycles() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0000;
        // 1343 master clocks owe 64 SPC cycles, and NOPs land exactly on 64.
        apu.catch_up(1343);
        assert_eq!(apu.spc_cycles(), 64);
        assert_eq!(apu.dsp.samples_run(), 2);
    }
}
