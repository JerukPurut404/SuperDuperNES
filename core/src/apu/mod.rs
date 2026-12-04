//! The audio processing unit: the SPC700 with its 64 KB of audio RAM, the four
//! CPU ports, the $F0-$FF I/O page, and the S-DSP register file.
//!
//! Timing: the SPC700 runs whole instructions. `catch_up` runs them until the
//! SPC has reached the master-clock time it is owed. The last instruction can
//! run past that time by up to MAX_INSTRUCTION_CYCLES - 1 cycles. The extra
//! cycles are kept, so the next catch-up runs that much less.
//!
//! Halts: SLEEP and STOP halt the SPC700 until reset. Time keeps passing, but
//! no instruction runs.
//!
//! Faults: since A2c every SPC700 opcode is implemented, so the fault path
//! cannot be reached from emulation. It stays as a guard: if it ever fires, the
//! SPC700 stops and time keeps passing. A test sets it directly.
//!
//! ASSUMPTION: until A3 maps the IPL boot ROM, the reset vector at $FFFE reads
//! zeroed ARAM. The SPC700 therefore starts at $0000 and runs NOPs.

pub mod clock;
pub mod spc700;

use crate::state::{StateError, StateReader, StateWriter};
use clock::SpcClock;
use spc700::{Spc700, SpcBus, Unimplemented};

/// CPU-side port addresses.
pub const APU_FIRST: u16 = 0x2140;
pub const APU_LAST: u16 = 0x2143;

pub const ARAM_SIZE: usize = 0x1_0000;
const DSP_REGS: usize = 128;

/// The longest SPC700 instruction in the reference tables is DIV, at 12 cycles.
pub const MAX_INSTRUCTION_CYCLES: u64 = 12;

/// SPC700-side addresses.
const IO_FIRST: u16 = 0x00F0;
const IO_LAST: u16 = 0x00FF;
const DSP_ADDR: u16 = 0x00F2;
const DSP_DATA: u16 = 0x00F3;
const SPC_PORT_FIRST: u16 = 0x00F4;
const SPC_PORT_LAST: u16 = 0x00F7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apu {
    clock: SpcClock,
    /// SPC cycles advanced so far: executed instructions plus halted time.
    ran: u64,
    cpu: Spc700,
    /// Set when the SPC700 meets an opcode it cannot run. Unreachable after A2c.
    fault: Option<Unimplemented>,
    aram: Vec<u8>,
    /// Written by the CPU at $2140-$2143; read by the SPC700 at $F4-$F7.
    cpu_to_spc: [u8; 4],
    /// Written by the SPC700 at $F4-$F7; read by the CPU at $2140-$2143.
    spc_to_cpu: [u8; 4],
    /// Raw storage for $F0-$FF. Entries 2 to 7 are never used, because $F2/$F3
    /// and $F4-$F7 have their own fields above.
    /// Placeholder: $F0 test, $F1 control, timers, and counters have no
    /// behaviour yet.
    io_page: [u8; 16],
    dsp_addr: u8,
    dsp_regs: [u8; DSP_REGS],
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
            fault: None,
            // Allocated once. The hot path never allocates.
            aram: vec![0; ARAM_SIZE],
            // ASSUMPTION: every port and register powers on as zero.
            cpu_to_spc: [0; 4],
            spc_to_cpu: [0; 4],
            io_page: [0; 16],
            dsp_addr: 0,
            dsp_regs: [0; DSP_REGS],
        };
        // The reset vector is read through the bus, which is `apu` itself. So
        // reset a separate CPU, then move it in.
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
        if self.fault.is_some() {
            // Faulted: time still passes, but no instruction runs.
            self.ran = self.ran.max(owed);
            return;
        }
        // Rust does not allow `self.cpu` and `self` to be borrowed mutably at
        // the same time, so the CPU is moved out while it runs.
        let mut cpu = std::mem::take(&mut self.cpu);
        while self.ran < owed && !cpu.halted {
            match cpu.step(self) {
                Ok(cycles) => self.ran += u64::from(cycles),
                Err(fault) => {
                    self.fault = Some(fault);
                    self.ran = self.ran.max(owed);
                    break;
                }
            }
        }
        // Halted: the rest of the owed time passes with no instruction.
        if cpu.halted {
            self.ran = self.ran.max(owed);
        }
        self.cpu = cpu;
    }

    /// SPC700 cycles advanced so far: whole instructions run, plus time spent
    /// halted. After a catch-up it is at least the owed time, and less than
    /// MAX_INSTRUCTION_CYCLES past it.
    pub fn spc_cycles(&self) -> u64 {
        self.ran
    }

    /// The fault that stopped the SPC700, if any. Always None in practice after A2c.
    pub fn spc_fault(&self) -> Option<Unimplemented> {
        self.fault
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

    /// SPC700-side read of ARAM or the $F0-$FF page.
    pub fn spc_read(&self, addr: u16) -> u8 {
        match addr {
            SPC_PORT_FIRST..=SPC_PORT_LAST => self.cpu_to_spc[usize::from(addr - SPC_PORT_FIRST)],
            DSP_ADDR => self.dsp_addr,
            DSP_DATA => self.dsp_regs[self.dsp_index()],
            IO_FIRST..=IO_LAST => self.io_page[usize::from(addr - IO_FIRST)],
            _ => self.aram[usize::from(addr)],
        }
    }

    /// SPC700-side write of ARAM or the $F0-$FF page.
    pub fn spc_write(&mut self, addr: u16, value: u8) {
        match addr {
            SPC_PORT_FIRST..=SPC_PORT_LAST => {
                self.spc_to_cpu[usize::from(addr - SPC_PORT_FIRST)] = value;
            }
            DSP_ADDR => self.dsp_addr = value,
            DSP_DATA => {
                let index = self.dsp_index();
                self.dsp_regs[index] = value;
            }
            IO_FIRST..=IO_LAST => self.io_page[usize::from(addr - IO_FIRST)] = value,
            _ => self.aram[usize::from(addr)] = value,
        }
    }

    /// ASSUMPTION: bit 7 of the DSP address is ignored, so $8C selects the
    /// same register as $0C. Not checked against a source yet.
    fn dsp_index(&self) -> usize {
        usize::from(self.dsp_addr & 0x7F)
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
        out.put_bool(self.fault.is_some());
        let (opcode, address) = self.fault.map_or((0, 0), |f| (f.opcode, f.address));
        out.put_u8(opcode);
        out.put_u16(address);
        out.put_bytes(&self.cpu_to_spc);
        out.put_bytes(&self.spc_to_cpu);
        out.put_bytes(&self.io_page);
        out.put_u8(self.dsp_addr);
        out.put_bytes(&self.dsp_regs);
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
        let faulted = input.get_bool()?;
        let opcode = input.get_u8()?;
        let address = input.get_u16()?;
        let fault = faulted.then_some(Unimplemented { opcode, address });

        let mut cpu_to_spc = [0u8; 4];
        cpu_to_spc.copy_from_slice(&input.get_bytes(4)?);
        let mut spc_to_cpu = [0u8; 4];
        spc_to_cpu.copy_from_slice(&input.get_bytes(4)?);
        let mut io_page = [0u8; 16];
        io_page.copy_from_slice(&input.get_bytes(16)?);
        let dsp_addr = input.get_u8()?;
        let mut dsp_regs = [0u8; DSP_REGS];
        dsp_regs.copy_from_slice(&input.get_bytes(DSP_REGS)?);
        let aram = input.get_bytes(ARAM_SIZE)?;

        Ok(Self {
            clock,
            ran,
            cpu,
            fault,
            aram,
            cpu_to_spc,
            spc_to_cpu,
            io_page,
            dsp_addr,
            dsp_regs,
        })
    }
}

impl SpcBus for Apu {
    fn read(&mut self, addr: u16) -> u8 {
        self.spc_read(addr)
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
        // ASSUMPTION: bit 7 of the address is ignored.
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
    fn spc_starts_at_0000_and_runs_whole_instructions() {
        let mut apu = Apu::new();
        // 1000 master clocks is 47.7 SPC cycles. NOPs take 2 cycles each, so
        // the SPC stops at 48 after 24 NOPs, and PC is $0018.
        apu.catch_up(1000);
        assert_eq!(apu.spc_cycles(), 48);
        assert_eq!(apu.cpu.pc, 0x0018);
        assert_eq!(apu.spc_fault(), None);
    }

    #[test]
    fn an_instruction_can_overshoot_and_the_overshoot_is_kept() {
        let mut apu = Apu::new();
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
        apu.spc_write(0x0000, 0xEF); // SLEEP
        apu.spc_write(0x0001, 0xE8); // MOV A,#$55: must not run
        apu.spc_write(0x0002, 0x55);
        apu.catch_up(1000);
        assert!(apu.cpu.halted);
        assert_eq!(apu.spc_fault(), None, "SLEEP is a halt, not a fault");
        assert_eq!((apu.cpu.pc, apu.cpu.a), (0x0001, 0x00));
        assert_eq!(apu.spc_cycles(), 47);
        apu.catch_up(5000); // owed 238: time passes, nothing runs
        assert_eq!(apu.spc_cycles(), 238);
        assert_eq!((apu.cpu.pc, apu.cpu.a), (0x0001, 0x00));
    }

    #[test]
    fn a_recorded_fault_stops_the_spc_and_time_keeps_passing() {
        // After A2c no opcode reaches the fault path, so the guard is tested by
        // setting the fault directly. Address 0000 holds NOPs, which would move
        // PC if the guard did not stop them.
        let mut apu = Apu::new();
        apu.fault = Some(Unimplemented {
            opcode: 0x00,
            address: 0x0000,
        });
        apu.catch_up(1000);
        assert_eq!(apu.spc_cycles(), 47);
        assert_eq!(apu.cpu.pc, 0x0000);
        apu.catch_up(5000);
        assert_eq!(apu.spc_cycles(), 238);
        assert_eq!(apu.cpu.pc, 0x0000);
    }

    #[test]
    fn halt_and_registers_survive_a_save_state() {
        let mut apu = Apu::new();
        apu.spc_write(0x0000, 0xEF); // SLEEP
        apu.catch_up(1000);
        apu.cpu.a = 0x5A;
        let mut out = StateWriter::new();
        apu.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let restored = Apu::parse(&mut input).expect("parse should succeed");
        assert_eq!(restored, apu);
        assert!(restored.cpu.halted);
        assert_eq!(restored.spc_fault(), None);
    }

    #[test]
    fn fault_guard_survives_a_save_state() {
        let mut apu = Apu::new();
        apu.fault = Some(Unimplemented {
            opcode: 0x5C,
            address: 0x1234,
        });
        let mut out = StateWriter::new();
        apu.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let restored = Apu::parse(&mut input).expect("parse should succeed");
        assert_eq!(restored, apu);
        assert_eq!(
            restored.spc_fault(),
            Some(Unimplemented {
                opcode: 0x5C,
                address: 0x1234,
            })
        );
    }
}
