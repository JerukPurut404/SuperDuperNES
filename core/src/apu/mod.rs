//! The audio processing unit: the SPC700 side of the four CPU ports, 64 KB of
//! audio RAM, the $F0-$FF I/O page, and the S-DSP register file.
//!
//! A1 scope: no SPC700 instructions run yet. Tests reach the SPC700 side
//! through `spc_read` and `spc_write`. The IPL boot ROM is not mapped, so
//! $FFC0-$FFFF is ordinary RAM until A3.
//!
//! Timing: before the CPU touches a port, the SPC clock is brought up to the
//! current master time (`catch_up`). The frame code also calls it at each
//! scanline start.

pub mod clock;
pub mod spc700;

use crate::state::{StateError, StateReader, StateWriter};
use clock::SpcClock;

/// CPU-side port addresses.
pub const APU_FIRST: u16 = 0x2140;
pub const APU_LAST: u16 = 0x2143;

pub const ARAM_SIZE: usize = 0x1_0000;
const DSP_REGS: usize = 128;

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
        Self {
            clock: SpcClock::starting_at(master),
            // Allocated once. The hot path never allocates.
            aram: vec![0; ARAM_SIZE],
            // ASSUMPTION: every port and register powers on as zero.
            cpu_to_spc: [0; 4],
            spc_to_cpu: [0; 4],
            io_page: [0; 16],
            dsp_addr: 0,
            dsp_regs: [0; DSP_REGS],
        }
    }

    /// Brings the SPC clock up to master time `master`.
    pub fn catch_up(&mut self, master: u64) {
        self.clock.advance_to(master);
    }

    /// Whole SPC cycles run so far.
    pub fn spc_cycles(&self) -> u64 {
        self.clock.cycles()
    }

    /// CPU read of port `index` (0 to 3, the offset from $2140).
    /// Catches the SPC clock up to `now` first.
    pub fn cpu_read(&mut self, index: usize, now: u64) -> u8 {
        self.catch_up(now);
        self.spc_to_cpu[index]
    }

    /// CPU write of port `index` (0 to 3). Catches the SPC clock up to `now` first.
    pub fn cpu_write(&mut self, index: usize, value: u8, now: u64) {
        self.catch_up(now);
        self.cpu_to_spc[index] = value;
    }

    /// Side-effect-free read of what the CPU would see on port `index`.
    /// Does not catch up, so it can lag the SPC until the next catch-up.
    pub fn peek_cpu(&self, index: usize) -> u8 {
        self.spc_to_cpu[index]
    }

    /// SPC700-side read. Used by tests until the SPC700 exists.
    pub fn spc_read(&self, addr: u16) -> u8 {
        match addr {
            SPC_PORT_FIRST..=SPC_PORT_LAST => self.cpu_to_spc[usize::from(addr - SPC_PORT_FIRST)],
            DSP_ADDR => self.dsp_addr,
            DSP_DATA => self.dsp_regs[self.dsp_index()],
            IO_FIRST..=IO_LAST => self.io_page[usize::from(addr - IO_FIRST)],
            _ => self.aram[usize::from(addr)],
        }
    }

    /// SPC700-side write. Used by tests until the SPC700 exists.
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
            aram,
            cpu_to_spc,
            spc_to_cpu,
            io_page,
            dsp_addr,
            dsp_regs,
        })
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
        assert_eq!(
            m.bus.apu.spc_cycles(),
            m.clock() * SPC_NUMERATOR / MASTER_DENOMINATOR
        );
    }

    #[test]
    fn one_frame_runs_17038_spc_cycles() {
        let mut m = Machine::new();
        m.start_video();
        let frame = u64::from(LINES_PER_FRAME) * LINE_CLOCKS;
        m.idle(frame + 1);
        assert_eq!(m.bus.apu.spc_cycles(), 17_038);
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
}
