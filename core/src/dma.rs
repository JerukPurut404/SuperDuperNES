//! General-purpose DMA and HDMA: channel registers, the enable registers,
//! byte-by-byte planning, and the per-line rules for HDMA tables.
//!
//! This module never touches the bus or the clock. The machine runs the
//! transfers (cpu/access.rs for general DMA, hdma.rs for HDMA), so scheduler
//! events fire between bytes.
//!
//! ASSUMPTION (whole file): the mode table, the zero-count rule, the 8-bit
//! B-bus adder, the clock costs, and the readability of $43x0-$43xB and
//! $43xF are from memory, not from a checked source. The register sheet's
//! transfer table conflicts with itself; check modes 0-7 against a second
//! source before relying on them.

use crate::state::{StateError, StateReader, StateWriter};

pub const DMA_FIRST: u16 = 0x4300;
pub const DMA_LAST: u16 = 0x437F;
/// Write-only. Bits 0-7 start general-purpose DMA on the matching channel.
pub const MDMAEN: u16 = 0x420B;
/// Write-only. Bit n enables HDMA on channel n. HDMA runs from the scanline
/// events (hdma.rs).
pub const HDMAEN: u16 = 0x420C;
pub const CHANNELS: usize = 8;

/// ASSUMPTION: 8 master clocks per byte moved, whatever the ROM speed.
pub const BYTE_CLOCKS: u64 = 8;
/// ASSUMPTION: 8 master clocks of setup for each channel that runs.
pub const CHANNEL_SETUP_CLOCKS: u64 = 8;

const CONTROL_DIRECTION_B_TO_A: u8 = 0x80;
/// DMAPx bit 6: HDMA indirect mode. From the register sheet.
const CONTROL_INDIRECT: u8 = 0x40;
const CONTROL_DECREMENT: u8 = 0x10;
const CONTROL_FIXED: u8 = 0x08;
const CONTROL_MODE: u8 = 0x07;

/// HDMA line counter: bits 6-0 hold the lines left in the block.
const HDMA_COUNT: u8 = 0x7F;
/// HDMA line counter: bit 7 set means the block repeats its data every line.
const HDMA_REPEAT: u8 = 0x80;

/// B-bus offsets from BBADx for each transfer mode, repeated per byte.
/// ASSUMPTION: standard table; see the file note.
const PATTERNS: [&[u8]; 8] = [
    &[0],
    &[0, 1],
    &[0, 0],
    &[0, 0, 1, 1],
    &[0, 1, 2, 3],
    &[0, 1, 0, 1],
    &[0, 0],
    &[0, 0, 1, 1],
];

/// One channel's registers, $43x0 through $43xF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Channel {
    pub control: u8, // $43x0 DMAPx
    pub b_addr: u8,  // $43x1 BBADx: low byte of $21xx
    pub a_addr: u16, // $43x2/$43x3 A1Tx: source offset; HDMA table start
    pub a_bank: u8,  // $43x4 A1Bx: source bank; HDMA table bank
    pub count: u16,  // $43x5/$43x6 DASx: GP-DMA size (0 means 65536, ASSUMPTION);
    // HDMA indirect data address
    pub indirect_bank: u8, // $43x7 DASBx: HDMA indirect data bank
    pub table_addr: u16,   // $43x8/$43x9 A2Ax: HDMA table pointer within A1Bx
    pub line_counter: u8,  // $43xA NTRLx: HDMA lines left in the current block
    pub unused: u8,        // $43xB, mirrored at $43xF
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dma {
    pub channels: [Channel; CHANNELS],
    /// $420C as last written.
    pub hdmaen: u8,
    /// Channels whose HDMA table is still running this frame. Set from `hdmaen`
    /// at line 0 and cleared when a table ends. ASSUMPTION: a channel that is
    /// disabled and then re-enabled mid-frame resumes where it stopped.
    pub hdma_running: u8,
}

/// Split a $43xx address into (channel index, register number 0-15).
fn decode(addr: u16) -> Option<(usize, u8)> {
    if !(DMA_FIRST..=DMA_LAST).contains(&addr) {
        return None;
    }
    let offset = addr - DMA_FIRST;
    Some(((offset >> 4) as usize, (offset & 0x0F) as u8))
}

/// Channel indexes enabled in an MDMAEN or HDMAEN mask, lowest first.
pub fn channels_in(mask: u8) -> impl Iterator<Item = usize> {
    (0..CHANNELS).filter(move |&i| mask & (1 << i) != 0)
}

/// What an HDMA channel does on one line, decided from its line counter alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdmaLine {
    /// Inside a block. `counter` is the value to store. `transfer` says
    /// whether this line moves data.
    Mid { counter: u8, transfer: bool },
    /// The block has ended. Read a header byte from the table, then call
    /// `start_block` with it.
    NeedsHeader,
}

/// Decides one line of an HDMA channel from its line counter.
pub fn hdma_line(counter: u8) -> HdmaLine {
    if counter & HDMA_COUNT == 0 {
        return HdmaLine::NeedsHeader;
    }
    HdmaLine::Mid {
        // The count is nonzero, so subtracting one never borrows into bit 7.
        counter: counter - 1,
        transfer: counter & HDMA_REPEAT != 0,
    }
}

/// Starts a block from its header byte. Returns the counter for the block's
/// first line. The caller transfers on that line. None means a zero count,
/// which ends the channel for this frame.
pub fn start_block(header: u8) -> Option<u8> {
    (header & HDMA_COUNT != 0).then(|| header - 1)
}

/// B-bus offsets written per line by HDMA mode `control & 7`.
pub fn hdma_offsets(control: u8) -> &'static [u8] {
    PATTERNS[usize::from(control & CONTROL_MODE)]
}

/// True when HDMA reads its data through a pointer (indirect mode).
pub fn hdma_is_indirect(control: u8) -> bool {
    control & CONTROL_INDIRECT != 0
}

impl Dma {
    /// Read a DMA register. None means the address is not a DMA register
    /// (or is one of the unmapped slots $43xC-$43xE), so the bus should
    /// return open bus.
    pub fn read(&self, addr: u16) -> Option<u8> {
        let (index, reg) = decode(addr)?;
        let ch = &self.channels[index];
        match reg {
            0x0 => Some(ch.control),
            0x1 => Some(ch.b_addr),
            0x2 => Some(ch.a_addr as u8),
            0x3 => Some((ch.a_addr >> 8) as u8),
            0x4 => Some(ch.a_bank),
            0x5 => Some(ch.count as u8),
            0x6 => Some((ch.count >> 8) as u8),
            0x7 => Some(ch.indirect_bank),
            0x8 => Some(ch.table_addr as u8),
            0x9 => Some((ch.table_addr >> 8) as u8),
            0xA => Some(ch.line_counter),
            0xB | 0xF => Some(ch.unused),
            _ => None,
        }
    }

    /// Write a DMA register. Unmapped slots and addresses outside the
    /// block are ignored.
    pub fn write(&mut self, addr: u16, value: u8) {
        let Some((index, reg)) = decode(addr) else {
            return;
        };
        let ch = &mut self.channels[index];
        match reg {
            0x0 => ch.control = value,
            0x1 => ch.b_addr = value,
            0x2 => ch.a_addr = (ch.a_addr & 0xFF00) | u16::from(value),
            0x3 => ch.a_addr = (ch.a_addr & 0x00FF) | (u16::from(value) << 8),
            0x4 => ch.a_bank = value,
            0x5 => ch.count = (ch.count & 0xFF00) | u16::from(value),
            0x6 => ch.count = (ch.count & 0x00FF) | (u16::from(value) << 8),
            0x7 => ch.indirect_bank = value,
            0x8 => ch.table_addr = (ch.table_addr & 0xFF00) | u16::from(value),
            0x9 => ch.table_addr = (ch.table_addr & 0x00FF) | (u16::from(value) << 8),
            0xA => ch.line_counter = value,
            0xB | 0xF => ch.unused = value,
            _ => {}
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.put_u8(self.hdmaen);
        w.put_u8(self.hdma_running);
        for ch in &self.channels {
            w.put_u8(ch.control);
            w.put_u8(ch.b_addr);
            w.put_u16(ch.a_addr);
            w.put_u8(ch.a_bank);
            w.put_u16(ch.count);
            w.put_u8(ch.indirect_bank);
            w.put_u16(ch.table_addr);
            w.put_u8(ch.line_counter);
            w.put_u8(ch.unused);
        }
    }

    pub fn parse(r: &mut StateReader) -> Result<Self, StateError> {
        let mut dma = Self {
            hdmaen: r.get_u8()?,
            hdma_running: r.get_u8()?,
            ..Self::default()
        };
        for ch in &mut dma.channels {
            ch.control = r.get_u8()?;
            ch.b_addr = r.get_u8()?;
            ch.a_addr = r.get_u16()?;
            ch.a_bank = r.get_u8()?;
            ch.count = r.get_u16()?;
            ch.indirect_bank = r.get_u8()?;
            ch.table_addr = r.get_u16()?;
            ch.line_counter = r.get_u8()?;
            ch.unused = r.get_u8()?;
        }
        Ok(dma)
    }
}

/// One byte to move: where it comes from and where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteMove {
    /// 24-bit A-bus address.
    pub a_address: u32,
    /// Full B-bus address, $2100-$21FF.
    pub b_address: u16,
    /// true: A-bus to B-bus (write B). false: B-bus to A-bus (read B).
    pub a_to_b: bool,
}

/// A running general-purpose transfer on one channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transfer {
    control: u8,
    b_base: u8,
    a_bank: u8,
    a_addr: u16,
    remaining: u32,
    phase: usize,
}

impl Transfer {
    pub fn start(regs: &Channel) -> Self {
        let remaining = match regs.count {
            0 => 0x1_0000,
            n => u32::from(n),
        };
        Self {
            control: regs.control,
            b_base: regs.b_addr,
            a_bank: regs.a_bank,
            a_addr: regs.a_addr,
            remaining,
            phase: 0,
        }
    }

    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    /// The next byte to move, advancing the transfer. None when finished.
    pub fn step(&mut self) -> Option<ByteMove> {
        if self.remaining == 0 {
            return None;
        }
        let pattern = PATTERNS[usize::from(self.control & CONTROL_MODE)];
        let offset = pattern[self.phase % pattern.len()];
        let mv = ByteMove {
            a_address: (u32::from(self.a_bank) << 16) | u32::from(self.a_addr),
            b_address: 0x2100 | u16::from(self.b_base.wrapping_add(offset)),
            a_to_b: (self.control & CONTROL_DIRECTION_B_TO_A) == 0,
        };

        self.phase += 1;
        self.remaining -= 1;
        // The A-bus address moves inside its bank; the bank never changes.
        if (self.control & CONTROL_FIXED) == 0 {
            self.a_addr = if (self.control & CONTROL_DECREMENT) == 0 {
                self.a_addr.wrapping_add(1)
            } else {
                self.a_addr.wrapping_sub(1)
            };
        }
        Some(mv)
    }

    /// Write the current source address and remaining count back to the
    /// channel registers.
    pub fn finish(&self, regs: &mut Channel) {
        regs.a_addr = self.a_addr;
        regs.count = (self.remaining & 0xFFFF) as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(control: u8, b_addr: u8, a_addr: u16, a_bank: u8, count: u16) -> Channel {
        Channel {
            control,
            b_addr,
            a_addr,
            a_bank,
            count,
            ..Channel::default()
        }
    }

    fn moves(regs: &Channel, n: usize) -> Vec<ByteMove> {
        let mut t = Transfer::start(regs);
        (0..n).filter_map(|_| t.step()).collect()
    }

    fn b_addresses(regs: &Channel, n: usize) -> Vec<u16> {
        moves(regs, n).iter().map(|m| m.b_address).collect()
    }

    #[test]
    fn register_writes_read_back_per_channel() {
        let mut dma = Dma::default();
        dma.write(0x4302, 0xCD);
        dma.write(0x4303, 0xAB);
        dma.write(0x4325, 0x12);
        dma.write(0x4326, 0x03);
        assert_eq!(dma.read(0x4302), Some(0xCD));
        assert_eq!(dma.read(0x4303), Some(0xAB));
        assert_eq!(dma.read(0x4325), Some(0x12));
        assert_eq!(dma.read(0x4326), Some(0x03));
        assert_eq!(dma.read(0x4315), Some(0x00)); // channel 1 untouched
    }

    #[test]
    fn unmapped_slots_are_open_bus_and_b_and_f_mirror() {
        let mut dma = Dma::default();
        dma.write(0x430C, 0x55);
        assert_eq!(dma.read(0x430C), None);
        assert_eq!(dma.read(0x430D), None);
        assert_eq!(dma.read(0x430E), None);
        dma.write(0x430F, 0x77);
        assert_eq!(dma.read(0x430B), Some(0x77));
        assert_eq!(dma.read(0x430F), Some(0x77));
    }

    #[test]
    fn addresses_outside_the_block_are_not_dma() {
        let mut dma = Dma::default();
        assert_eq!(dma.read(0x42FF), None);
        assert_eq!(dma.read(0x4380), None);
        dma.write(0x4380, 0xFF); // must not panic or change channel 0
        assert_eq!(dma.channels[0], Channel::default());
    }

    #[test]
    fn mode_0_writes_one_register() {
        let regs = channel(0x00, 0x18, 0x0000, 0x00, 3);
        assert_eq!(b_addresses(&regs, 3), vec![0x2118, 0x2118, 0x2118]);
    }

    #[test]
    fn mode_1_alternates_two_registers() {
        let regs = channel(0x01, 0x18, 0x0000, 0x00, 4);
        assert_eq!(b_addresses(&regs, 4), vec![0x2118, 0x2119, 0x2118, 0x2119]);
    }

    #[test]
    fn mode_2_writes_the_same_register_twice() {
        let regs = channel(0x02, 0x18, 0x0000, 0x00, 4);
        assert_eq!(b_addresses(&regs, 4), vec![0x2118, 0x2118, 0x2118, 0x2118]);
    }

    #[test]
    fn mode_4_walks_four_registers() {
        let regs = channel(0x04, 0x00, 0x0000, 0x00, 5);
        assert_eq!(
            b_addresses(&regs, 5),
            vec![0x2100, 0x2101, 0x2102, 0x2103, 0x2100]
        );
    }

    #[test]
    fn direction_bit_selects_a_to_b_or_b_to_a() {
        let to_b = moves(&channel(0x00, 0x18, 0, 0, 1), 1);
        let from_b = moves(&channel(0x80, 0x18, 0, 0, 1), 1);
        assert!(to_b[0].a_to_b);
        assert!(!from_b[0].a_to_b);
    }

    #[test]
    fn source_increments_and_wraps_inside_its_bank() {
        let regs = channel(0x00, 0x18, 0xFFFE, 0x7E, 3);
        let a: Vec<u32> = moves(&regs, 3).iter().map(|m| m.a_address).collect();
        assert_eq!(a, vec![0x7E_FFFE, 0x7E_FFFF, 0x7E_0000]);
    }

    #[test]
    fn source_decrements_when_bit_4_is_set() {
        let regs = channel(0x10, 0x18, 0x0001, 0x00, 3);
        let a: Vec<u32> = moves(&regs, 3).iter().map(|m| m.a_address).collect();
        assert_eq!(a, vec![0x0001, 0x0000, 0x00_FFFF]);
    }

    #[test]
    fn fixed_source_does_not_move() {
        let regs = channel(0x08, 0x18, 0x1234, 0x7E, 3);
        let a: Vec<u32> = moves(&regs, 3).iter().map(|m| m.a_address).collect();
        assert_eq!(a, vec![0x7E_1234, 0x7E_1234, 0x7E_1234]);
    }

    #[test]
    fn b_address_wraps_inside_the_21xx_page() {
        let regs = channel(0x01, 0xFF, 0x0000, 0x00, 2);
        assert_eq!(b_addresses(&regs, 2), vec![0x21FF, 0x2100]);
    }

    #[test]
    fn zero_count_means_65536_bytes() {
        let regs = channel(0x00, 0x18, 0, 0, 0);
        assert_eq!(Transfer::start(&regs).remaining(), 0x1_0000);
    }

    #[test]
    fn finish_writes_back_address_and_count() {
        let mut regs = channel(0x00, 0x18, 0x1000, 0x00, 4);
        let mut t = Transfer::start(&regs);
        for _ in 0..3 {
            t.step();
        }
        t.finish(&mut regs);
        assert_eq!(regs.a_addr, 0x1003);
        assert_eq!(regs.count, 1);
    }

    #[test]
    fn channels_in_mask_is_lowest_first() {
        let order: Vec<usize> = channels_in(0b1010_0001).collect();
        assert_eq!(order, vec![0, 5, 7]);
    }

    #[test]
    fn non_repeat_block_transfers_on_its_first_line_only() {
        // The caller transfers on the header line. These steps cover the rest.
        assert_eq!(start_block(0x03), Some(0x02));
        assert_eq!(
            hdma_line(0x02),
            HdmaLine::Mid {
                counter: 0x01,
                transfer: false
            }
        );
        assert_eq!(
            hdma_line(0x01),
            HdmaLine::Mid {
                counter: 0x00,
                transfer: false
            }
        );
        assert_eq!(hdma_line(0x00), HdmaLine::NeedsHeader);
    }

    #[test]
    fn repeat_block_transfers_on_every_line() {
        assert_eq!(start_block(0x82), Some(0x81));
        assert_eq!(
            hdma_line(0x81),
            HdmaLine::Mid {
                counter: 0x80,
                transfer: true
            }
        );
        assert_eq!(hdma_line(0x80), HdmaLine::NeedsHeader);
    }

    #[test]
    fn zero_count_ends_the_table_even_with_the_repeat_bit() {
        assert_eq!(start_block(0x00), None);
        assert_eq!(start_block(0x80), None);
    }

    #[test]
    fn indirect_bit_and_mode_pick_the_offsets() {
        assert!(hdma_is_indirect(0x40));
        assert!(!hdma_is_indirect(0x05));
        assert_eq!(hdma_offsets(0x02), &[0u8, 0][..]);
        assert_eq!(hdma_offsets(0x44), &[0u8, 1, 2, 3][..]);
    }

    #[test]
    fn dma_state_round_trips() {
        let mut dma = Dma::default();
        dma.write(0x4300, 0x41);
        dma.write(0x4302, 0x34);
        dma.write(0x4303, 0x12);
        dma.write(0x4375, 0x99);
        dma.hdmaen = 0x05;
        dma.hdma_running = 0x03;
        let mut w = StateWriter::new();
        dma.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(Dma::parse(&mut r), Ok(dma));
    }
}
