//! Costed CPU bus access. Every CPU read, write, fetch, and internal cycle
//! goes through these methods, so the clock advances and due events are
//! serviced at the access that crosses them, not at the end of the instruction.
//!
//! This is an `impl Machine` block in its own module. Rust lets one crate
//! spread a type's methods across several modules, so machine.rs is untouched.

use crate::machine::Machine;
use crate::scheduler::EventKind;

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

    /// Fires every event whose time has arrived. Called after each costed access.
    pub(crate) fn service_events(&mut self) {
        let now = self.bus.clock;
        while let Some((at, kind)) = self.scheduler.pop_due(now) {
            self.on_event(at, kind);
        }
    }

    /// Handles one due event. Milestone 2 has no consumers yet, so this is the
    /// dispatch point where PPU, DMA, and IRQ will attach later.
    fn on_event(&mut self, _at: u64, kind: EventKind) {
        match kind {
            EventKind::Nmi => self.cpu.nmi_pending = true,
            EventKind::Irq => self.cpu.irq_pending = true,
            EventKind::ScanlineStart | EventKind::Hblank | EventKind::Vblank => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
