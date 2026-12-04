//! HDMA: table-driven transfers, one pass per visible line.
//!
//! Line 0 is set up at its own scanline start, after the table pointers are
//! restarted. Lines 1 to 223 are set up at the H-blank of the line before
//! them, so the writes land between one line's drawing and the next.
//!
//! The per-line decisions live in dma.rs, which has no bus or clock. This
//! file runs them against the bus.
//!
//! Time: HDMA pays its cost with `charge`. That moves the clock forward and
//! fires no events. HDMA must not call `idle` or `service_events`. A nested
//! event loop could start the next scanline before this line's tables are
//! finished, which would draw a half-updated frame. Events that come due
//! during an HDMA burst fire right after it.
//!
//! ASSUMPTION (whole file): see the 6b list in RUST-NOTES.md.

use crate::dma::{
    channels_in, hdma_is_indirect, hdma_line, hdma_offsets, start_block, Channel, HdmaLine,
    BYTE_CLOCKS,
};
use crate::machine::Machine;

/// ASSUMPTION: 8 master clocks of overhead per running channel per line.
/// Check this against the register sheet's HDMA timing section.
pub const HDMA_CHANNEL_CLOCKS: u64 = 8;

impl Machine {
    /// Start of frame: every enabled channel restarts at the top of its table.
    pub(crate) fn hdma_init(&mut self) {
        let enabled = self.bus.dma.hdmaen;
        self.bus.dma.hdma_running = enabled;
        for index in channels_in(enabled) {
            let ch = &mut self.bus.dma.channels[index];
            ch.table_addr = ch.a_addr;
            ch.line_counter = 0;
        }
    }

    /// Runs every channel that is still live this frame and enabled now.
    pub(crate) fn run_hdma_line(&mut self) {
        let live = self.bus.dma.hdma_running & self.bus.dma.hdmaen;
        for index in channels_in(live) {
            self.run_hdma_channel(index);
        }
    }

    fn run_hdma_channel(&mut self, index: usize) {
        self.charge(HDMA_CHANNEL_CLOCKS);
        // Copy the channel out, work on the copy, and write it back at the end.
        // A reference into self.bus would conflict with the &mut self calls below.
        let mut ch = self.bus.dma.channels[index];
        match self.hdma_advance(&mut ch) {
            None => self.bus.dma.hdma_running &= !(1u8 << index),
            Some(true) => self.hdma_transfer(&mut ch),
            Some(false) => {}
        }
        self.bus.dma.channels[index] = ch;
    }

    /// Moves time forward with no events fired. Events due during the
    /// charge fire at the next normal service point.
    fn charge(&mut self, cycles: u64) {
        self.bus.clock += cycles;
    }

    /// Moves the channel to this line. Returns whether data moves on this
    /// line, or None when the table has ended.
    fn hdma_advance(&mut self, ch: &mut Channel) -> Option<bool> {
        match hdma_line(ch.line_counter) {
            HdmaLine::Mid { counter, transfer } => {
                ch.line_counter = counter;
                Some(transfer)
            }
            HdmaLine::NeedsHeader => {
                let header = self.hdma_read(ch.a_bank, &mut ch.table_addr);
                // `?` returns None from this function when the header is zero.
                let counter = start_block(header)?;
                ch.line_counter = counter;
                if hdma_is_indirect(ch.control) {
                    let lo = self.hdma_read(ch.a_bank, &mut ch.table_addr);
                    let hi = self.hdma_read(ch.a_bank, &mut ch.table_addr);
                    ch.count = u16::from_le_bytes([lo, hi]);
                }
                // The first line of every block transfers.
                Some(true)
            }
        }
    }

    /// Moves one line's data: one byte per offset in the mode's pattern.
    /// ASSUMPTION: HDMA is always A-bus to B-bus; the direction bit is ignored.
    fn hdma_transfer(&mut self, ch: &mut Channel) {
        let indirect = hdma_is_indirect(ch.control);
        for &offset in hdma_offsets(ch.control) {
            let value = if indirect {
                self.hdma_read(ch.indirect_bank, &mut ch.count)
            } else {
                self.hdma_read(ch.a_bank, &mut ch.table_addr)
            };
            let b_address = 0x2100 | u16::from(ch.b_addr.wrapping_add(offset));
            self.bus.dma_b_write(b_address, value);
        }
    }

    /// Reads one HDMA byte at bank:pointer, advances the pointer inside its
    /// bank, and charges one byte time.
    fn hdma_read(&mut self, bank: u8, pointer: &mut u16) -> u8 {
        self.charge(BYTE_CLOCKS);
        let address = (u32::from(bank) << 16) | u32::from(*pointer);
        *pointer = pointer.wrapping_add(1);
        self.bus.dma_a_read(address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{LINES_PER_FRAME, LINE_CLOCKS};

    /// Cost of a one-byte HDMA line: channel overhead, header, and one data byte.
    const LINE0_HDMA_COST: u64 = HDMA_CHANNEL_CLOCKS + 2 * BYTE_CLOCKS;

    /// Table at $7E:0200 (`table` bytes). Channel 0 writes to the WRAM port
    /// ($2180), which stores bytes at $7E:0100 and advances. HDMA is enabled
    /// when `enabled`. The frame runs to its next line 0, so the table is
    /// read from the top.
    fn rig(control: u8, table: &[u8], enabled: bool) -> Machine {
        let mut m = Machine::new();
        rig_on(&mut m, control, table, enabled);
        m
    }

    fn rig_on(m: &mut Machine, control: u8, table: &[u8], enabled: bool) {
        for (i, &byte) in table.iter().enumerate() {
            m.write(0x7E_0200 + i as u32, byte);
        }
        m.write(0x00_4300, control);
        m.write(0x00_4301, 0x80); // B-bus $2180
        m.write(0x00_4302, 0x00); // table at $0200
        m.write(0x00_4303, 0x02);
        m.write(0x00_4304, 0x7E); // table bank $7E
        m.write(0x00_4307, 0x7E); // indirect data bank $7E
        m.write(0x00_2181, 0x00); // WRAM port at $7E:0100
        m.write(0x00_2182, 0x01);
        m.write(0x00_2183, 0x00);
        if enabled {
            m.write(0x00_420C, 0x01);
        }
        m.start_video();
        let frame = u64::from(LINES_PER_FRAME) * LINE_CLOCKS;
        let now = m.clock();
        m.idle(now.div_ceil(frame) * frame - now);
    }

    /// Like `rig`, plus one data byte at $7E:0300 for indirect tests.
    fn rig_indirect(table: &[u8]) -> Machine {
        let mut m = Machine::new();
        m.write(0x7E_0300, 0x55);
        rig_on(&mut m, 0x40, table, true);
        m
    }

    fn wram(m: &Machine, offset: u32, len: u32) -> Vec<u8> {
        (0..len)
            .map(|i| m.bus.peek(0x7E_0000 + offset + i))
            .collect()
    }

    #[test]
    fn hdma_writes_one_byte_per_line_through_the_wram_port() {
        // Each line: a one-line block with one data byte.
        let table = [
            0x01, 10, 0x01, 11, 0x01, 12, 0x01, 13, 0x01, 14, 0x01, 15, 0x00,
        ];
        let mut m = rig(0x00, &table, true);
        m.idle(5 * LINE_CLOCKS);
        assert_eq!(wram(&m, 0x100, 6), vec![10, 11, 12, 13, 14, 15]);
        assert_eq!(wram(&m, 0x106, 1), vec![0]);
    }

    #[test]
    fn repeat_block_reads_new_data_on_every_line() {
        // Repeat block of two lines: data 10 then 11. Then a one-line block with 99.
        // Then the zero terminator.
        let table = [0x82, 10, 11, 0x01, 99, 0x00];
        let mut m = rig(0x00, &table, true);
        m.idle(3 * LINE_CLOCKS);
        assert_eq!(wram(&m, 0x100, 3), vec![10, 11, 99]);
        assert_eq!(wram(&m, 0x103, 1), vec![0]);
        assert_eq!(m.bus.dma.hdma_running, 0, "the zero header ends the table");
    }

    #[test]
    fn indirect_block_reads_through_its_pointer() {
        let m = rig_indirect(&[0x02, 0x00, 0x03]);
        assert_eq!(wram(&m, 0x100, 2), vec![0x55, 0]);
        assert_eq!(m.bus.dma.channels[0].count, 0x0301);
    }

    #[test]
    fn channel_enabled_mid_frame_waits_for_the_next_frame() {
        let mut m = rig(0x00, &[0x01, 10, 0x00], false);
        m.write(0x00_420C, 0x01); // enabled after this frame's line 0
        m.idle(3 * LINE_CLOCKS);
        assert_eq!(m.bus.dma.hdma_running, 0);
        assert_eq!(wram(&m, 0x100, 1), vec![0]);
    }

    #[test]
    fn hdma_time_is_not_lost_when_it_outruns_an_enclosing_idle() {
        // Line 0 writes 10 and line 1 writes 11. Line 1's data is set up at the
        // H-blank of line 0, which is dot 274: 1096 clocks into the line.
        let mut m = rig(0x00, &[0x01, 10, 0x01, 11, 0x00], true);
        // rig stops just after line 0's own HDMA, so the line starts this far back.
        let line_start = m.clock() - LINE0_HDMA_COST;
        // End the idle at 1097, one clock past the H-blank. The H-blank's HDMA
        // then adds 24 clocks, so the true end is 1120.
        m.idle(1097 - LINE0_HDMA_COST);
        assert_eq!(wram(&m, 0x101, 1), vec![11]);
        assert_eq!(m.clock(), line_start + 1096 + LINE0_HDMA_COST);
    }
}
