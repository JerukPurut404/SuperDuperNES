//! Costed CPU bus access. Every CPU read, write, fetch, and internal cycle
//! goes through these methods, so the clock advances and due events are
//! serviced at the access that crosses them, not at the end of the instruction.
//!
//! This is an `impl Machine` block in its own module. Rust lets one crate
//! spread a type's methods across several modules, so machine.rs is untouched.

use crate::machine::Machine;
use crate::scheduler::EventKind;
use crate::sysregs::Requests;

const ADDR_MASK: u32 = 0x00FF_FFFF;

impl Machine {
    /// Costed read of one byte.
    pub fn read(&mut self, addr: u32) -> u8 {
        let value = self.bus.read(addr & ADDR_MASK);
        self.service_events();
        value
    }

    /// Costed write of one byte.
    pub fn write(&mut self, addr: u32, value: u8) {
        self.bus.write(addr & ADDR_MASK, value);
        self.service_events();
    }

    /// Costed 16-bit read, little-endian: two byte accesses.
    pub fn read16(&mut self, addr: u32) -> u16 {
        let lo = self.read(addr);
        let hi = self.read(addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    /// Costed 16-bit write, little-endian: two byte accesses.
    pub fn write16(&mut self, addr: u32, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        self.write(addr, lo);
        self.write(addr.wrapping_add(1), hi);
    }

    /// Instruction fetch at PB:PC. PC advances within the bank.
    pub fn fetch8(&mut self) -> u8 {
        let addr = self.cpu.regs.program_address();
        let value = self.read(addr);
        self.cpu.regs.pc = self.cpu.regs.pc.wrapping_add(1);
        value
    }

    pub fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8();
        let hi = self.fetch8();
        u16::from_le_bytes([lo, hi])
    }

    pub fn fetch24(&mut self) -> u32 {
        let lo = self.fetch8();
        let mid = self.fetch8();
        let hi = self.fetch8();
        u32::from(lo) | (u32::from(mid) << 8) | (u32::from(hi) << 16)
    }

    /// One internal CPU cycle with no bus access. ASSUMPTION: it costs the
    /// speed of the program region (PB:PC). Verify against your timing reference.
    pub fn internal_cycle(&mut self) {
        let regs = self.cpu.regs;
        let cost = crate::bus::lorom::access_cycles(regs.pb, regs.pc, self.bus.fast_rom);
        self.bus.clock += cost;
        self.service_events();
    }

    /// Delivers interrupt requests from registers, then fires every due event.
    /// Called after each costed access.
    pub(crate) fn service_events(&mut self) {
        let requests = self.bus.take_requests();
        self.apply_requests(requests);
        let now = self.bus.clock;
        while let Some((at, kind)) = self.scheduler.pop_due(now) {
            self.on_event(at, kind);
        }
    }

    /// Asserts the interrupt lines a register write or video event requested.
    pub(crate) fn apply_requests(&mut self, requests: Requests) {
        if requests.nmi {
            self.cpu.nmi_pending = true;
        }
        if requests.irq {
            self.cpu.irq_pending = true;
        }
    }

    /// Handles one due event. `at` is the time the event was scheduled for,
    /// which can be earlier than the clock when one access crosses several events.
    pub(crate) fn on_event(&mut self, at: u64, kind: EventKind) {
        match kind {
            EventKind::Nmi => self.cpu.nmi_pending = true,
            EventKind::Irq => self.cpu.irq_pending = true,
            EventKind::ScanlineStart => self.on_scanline_start(at),
            EventKind::Hblank => self.on_hblank(at),
            EventKind::Vblank => self.on_vblank(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{LINE_CLOCKS, VBLANK_LINE};
    use crate::sysregs::{HTIME_LOW, NMITIMEN};

    #[test]
    fn event_is_consumed_by_the_access_that_crosses_it() {
        let mut m = Machine::new();
        m.scheduler.schedule(5, EventKind::Hblank);
        m.read(0x000000); // WRAM costs 8 master cycles, so clock passes 5
        assert_eq!(m.clock(), 8);
        assert!(m.scheduler.is_empty());
    }

    #[test]
    fn future_event_waits_until_its_time() {
        let mut m = Machine::new();
        m.scheduler.schedule(100, EventKind::Vblank);
        m.read(0x000000);
        assert_eq!(m.scheduler.len(), 1);
    }

    #[test]
    fn word_access_is_little_endian_and_costs_two_bytes() {
        let mut m = Machine::new();
        m.write16(0x7E0010, 0xBEEF);
        assert_eq!(m.bus.peek(0x7E0010), 0xEF);
        assert_eq!(m.bus.peek(0x7E0011), 0xBE);
        let before = m.clock();
        assert_eq!(m.read16(0x7E0010), 0xBEEF);
        assert_eq!(m.clock() - before, 16);
    }

    #[test]
    fn vblank_nmi_reaches_the_cpu_when_enabled() {
        let mut m = Machine::new();
        let _ = m.bus.sysregs.write(NMITIMEN, 0x80);
        m.start_video();
        m.idle(u64::from(VBLANK_LINE) * LINE_CLOCKS + 1);
        assert!(m.cpu.nmi_pending);
    }

    #[test]
    fn vblank_without_nmi_enable_latches_nothing() {
        let mut m = Machine::new();
        m.start_video();
        m.idle(u64::from(VBLANK_LINE) * LINE_CLOCKS + 1);
        assert!(!m.cpu.nmi_pending);
    }

    #[test]
    fn h_timer_irq_reaches_the_cpu() {
        let mut m = Machine::new();
        let _ = m.bus.sysregs.write(HTIME_LOW, 100);
        let _ = m.bus.sysregs.write(NMITIMEN, 0x10);
        m.start_video();
        m.idle(100 * 4 - 1);
        assert!(!m.cpu.irq_pending);
        m.idle(1);
        assert!(m.cpu.irq_pending);
    }
}
