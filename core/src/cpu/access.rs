//! Costed CPU bus access, plus the DMA driver. Every CPU read, write, fetch,
//! and internal cycle goes through these methods, so the clock advances and
//! due events are serviced at the access that crosses them, not at the end
//! of the instruction.
//!
//! This is an `impl Machine` block in its own module. Rust lets one crate
//! spread a type's methods across several modules, so machine.rs is untouched
//! by the bus logic.

use crate::dma::{channels_in, ByteMove, Transfer, BYTE_CLOCKS, CHANNEL_SETUP_CLOCKS};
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

    /// Costed write of one byte. A $420B write runs the DMA it selects, and the
    /// CPU waits until that DMA finishes.
    pub fn write(&mut self, addr: u32, value: u8) {
        self.bus.write(addr & ADDR_MASK, value);
        self.service_events();
        self.run_pending_dma();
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
        // Same rule as a bus access: the header bit and MEMSEL must both be set.
        let fast = self.bus.fast_rom && self.bus.sysregs.memsel();
        let cost = crate::bus::lorom::access_cycles(regs.pb, regs.pc, fast);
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

    /// Runs the channels selected by $420B writes. The CPU does not run
    /// meanwhile, but the clock does, and events fire between bytes.
    ///
    /// The loop takes requests again after each round, so a $420B write made
    /// by a DMA byte starts its own transfer once the current one finishes.
    fn run_pending_dma(&mut self) {
        loop {
            let mask = self.bus.take_dma_request();
            if mask == 0 {
                break;
            }
            for index in channels_in(mask) {
                self.run_channel(index);
            }
        }
    }

    /// Runs one channel to completion. Each byte: advance the clock (firing due
    /// events), move the byte, then service anything the move raised.
    fn run_channel(&mut self, index: usize) {
        self.idle(CHANNEL_SETUP_CLOCKS);
        let mut transfer = Transfer::start(&self.bus.dma.channels[index]);
        while let Some(byte) = transfer.step() {
            self.idle(BYTE_CLOCKS);
            self.move_dma_byte(byte);
            self.service_events();
        }
        transfer.finish(&mut self.bus.dma.channels[index]);
    }

    fn move_dma_byte(&mut self, byte: ByteMove) {
        if byte.a_to_b {
            let value = self.bus.dma_a_read(byte.a_address);
            self.bus.dma_b_write(byte.b_address, value);
        } else {
            let value = self.bus.dma_b_read(byte.b_address);
            self.bus.dma_a_write(byte.a_address, value);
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

    /// A 32 KB ROM with no valid header, so it runs as SlowROM with no SRAM.
    fn test_rom() -> Vec<u8> {
        (0..0x8000u32).map(|i| (i as u8) ^ 0x5A).collect()
    }

    /// Channel 0: control, B-bus low byte (the register is $21xx), A-bus bank
    /// and address, and byte count. Written through the CPU path.
    fn setup_channel0(
        m: &mut Machine,
        control: u8,
        b_low: u8,
        a_bank: u8,
        a_addr: u16,
        count: u16,
    ) {
        let [a_lo, a_hi] = a_addr.to_le_bytes();
        let [c_lo, c_hi] = count.to_le_bytes();
        m.write(0x00_4300, control);
        m.write(0x00_4301, b_low);
        m.write(0x00_4302, a_lo);
        m.write(0x00_4303, a_hi);
        m.write(0x00_4304, a_bank);
        m.write(0x00_4305, c_lo);
        m.write(0x00_4306, c_hi);
    }

    #[test]
    fn dma_copies_rom_bytes_into_wram_through_the_port() {
        let mut m = Machine::new();
        let rom = test_rom();
        m.load_rom(&rom);
        // A-to-B, mode 0, B=$2180 (WMDATA), source $00:8000, 4 bytes.
        setup_channel0(&mut m, 0x00, 0x80, 0x00, 0x8000, 4);
        m.write(0x00_420B, 0x01);
        for (i, &expected) in rom.iter().enumerate().take(4) {
            assert_eq!(m.bus.peek(0x7E_0000 + i as u32), expected);
        }
    }

    #[test]
    fn dma_takes_setup_plus_eight_clocks_per_byte() {
        let mut m = Machine::new();
        m.load_rom(&test_rom());
        setup_channel0(&mut m, 0x00, 0x80, 0x00, 0x8000, 4);
        let before = m.clock();
        m.write(0x00_420B, 0x01);
        // The $420B write itself costs 6 (system register region).
        assert_eq!(
            m.clock() - before,
            6 + CHANNEL_SETUP_CLOCKS + 4 * BYTE_CLOCKS
        );
    }

    #[test]
    fn two_channels_run_in_order_and_registers_are_written_back() {
        let mut m = Machine::new();
        let rom = test_rom();
        m.load_rom(&rom);
        setup_channel0(&mut m, 0x00, 0x80, 0x00, 0x8000, 2);
        // Channel 1: A-to-B, B=$2180, source $00:8002, 1 byte.
        m.write(0x00_4310, 0x00);
        m.write(0x00_4311, 0x80);
        m.write(0x00_4312, 0x02);
        m.write(0x00_4313, 0x80);
        m.write(0x00_4314, 0x00);
        m.write(0x00_4315, 0x01);
        m.write(0x00_4316, 0x00);

        let before = m.clock();
        m.write(0x00_420B, 0b0000_0011);
        let expected =
            6 + (CHANNEL_SETUP_CLOCKS + 2 * BYTE_CLOCKS) + (CHANNEL_SETUP_CLOCKS + BYTE_CLOCKS);
        assert_eq!(m.clock() - before, expected);

        // Channel 0 wrote ROM bytes 0 and 1; channel 1 wrote byte 2 after them.
        assert_eq!(m.bus.peek(0x7E_0000), rom[0]);
        assert_eq!(m.bus.peek(0x7E_0001), rom[1]);
        assert_eq!(m.bus.peek(0x7E_0002), rom[2]);
        // Both channels finished: source advanced, count is zero.
        assert_eq!(m.bus.peek(0x00_4302), 0x02);
        assert_eq!(m.bus.peek(0x00_4305), 0x00);
        assert_eq!(m.bus.peek(0x00_4313), 0x80);
        assert_eq!(m.bus.peek(0x00_4315), 0x00);
    }

    #[test]
    fn b_to_a_copies_from_the_wram_port_into_wram() {
        let mut m = Machine::new();
        let data = [7u8, 8, 9, 10];
        for (i, &v) in data.iter().enumerate() {
            m.write(0x7E_0000 + i as u32, v);
        }
        // B-to-A, B=$2180 (WMDATA), destination $7E:0100, 4 bytes.
        setup_channel0(&mut m, 0x80, 0x80, 0x7E, 0x0100, 4);
        m.write(0x00_420B, 0x01);
        for (i, &v) in data.iter().enumerate() {
            assert_eq!(m.bus.peek(0x7E_0100 + i as u32), v);
        }
    }

    #[test]
    fn hdmaen_is_stored_and_does_not_start_a_transfer() {
        let mut m = Machine::new();
        m.load_rom(&test_rom());
        setup_channel0(&mut m, 0x00, 0x80, 0x00, 0x8000, 4);
        let before = m.clock();
        m.write(0x00_420C, 0x01);
        assert_eq!(m.clock() - before, 6);
        assert_eq!(m.bus.dma.hdmaen, 0x01);
    }

    /// 32 KB LoROM image with a FastROM header (map mode $30) and a valid checksum pair.
    fn fastrom_rom() -> Vec<u8> {
        let mut rom = vec![0xEAu8; 0x8000];
        rom[0x7FD5] = 0x30;
        rom[0x7FD7] = 0x05;
        rom[0x7FDC..0x7FDE].copy_from_slice(&0u16.to_le_bytes());
        rom[0x7FDE..0x7FE0].copy_from_slice(&0xFFFFu16.to_le_bytes());
        rom
    }

    #[test]
    fn internal_cycle_follows_memsel_like_a_bus_read() {
        let mut m = Machine::new();
        m.load_rom(&fastrom_rom());
        m.cpu.regs.pb = 0x80;
        m.cpu.regs.pc = 0x8000;
        let before = m.clock();
        m.internal_cycle();
        assert_eq!(m.clock() - before, 8); // MEMSEL clear: slow
        let _ = m.bus.sysregs.write(crate::sysregs::MEMSEL, 0x01);
        let before = m.clock();
        m.internal_cycle();
        assert_eq!(m.clock() - before, 6); // MEMSEL set: fast
    }
}
