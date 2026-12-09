//! Manual joypad serial port: $4016 (strobe, pad 1 data) and $4017 (pad 2 data).
//!
//! Games that read the pad by hand write bit 0 of $4016 high and then low,
//! then read one data bit per access. Auto-joypad ($4218-$421F) reads the same
//! button words through a separate path. This module holds the rules only.
//! `SysRegs` owns an instance, and the bus routes the two addresses to it.
//!
//! Bit order is the button word from bit 15 down to bit 4: B, Y, Select,
//! Start, Up, Down, Left, Right, A, X, L, R. Bits 3-0 read as 0 on a
//! standard pad. After 16 reads the line returns 1.
//!
//! ASSUMPTION (from snes9x's controls.cpp as relayed; not checked on hardware
//! or a test ROM):
//! - While the strobe is high, reads return bit 15 of the live state and do
//!   not advance the count.
//! - Each write with bit 0 set latches the state and restarts the count.
//! - A $4016 read keeps open bus in bits 7-2, clears bit 1, and puts the data
//!   bit in bit 0.
//! - A $4017 read also sets bits 4-2.
//! - Multitap pads 3 and 4 are not modelled.
//! - Pad 1 starts connected and pad 2 starts empty. An empty pad reads data
//!   bit 0 clear on every read and still advances its count (snes9x
//!   controls.cpp L3061-3063, the default branch of the read path).
//! - Auto-read (vblank) sets a pad's count to 16 only when that pad is
//!   connected (snes9x controls.cpp L3102-3103). An empty slot is left alone
//!   (controls.cpp L3135-3138).

use crate::state::{StateError, StateReader, StateWriter};

/// $4016: strobe write and pad 1 data read.
pub const JOYSER0: u16 = 0x4016;
/// $4017: pad 2 data read. Writes are ignored.
pub const JOYSER1: u16 = 0x4017;

/// Button bits that exist on a standard pad (B through R). Bits 3-0 read as 0.
const PAD_MASK: u16 = 0xFFF0;
/// Data bits per pad before the line returns 1.
const DATA_BITS: u8 = 16;
/// Bits 4-2 of a $4017 read (ASSUMPTION, see the module note).
const PORT_TWO_HIGH_BITS: u8 = 0x1C;

/// Serial state for both manual ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerialPads {
    /// Bit 0 of the last $4016 write.
    strobe: bool,
    /// Button words taken at the last write with the strobe high, masked to PAD_MASK.
    latched: [u16; 2],
    /// Data bits read since the last latch, per pad. Never above DATA_BITS.
    reads: [u8; 2],
    /// Whether a pad is plugged in. Pad 0 is the $4016 port, pad 1 the $4017 port.
    connected: [bool; 2],
}

impl Default for SerialPads {
    /// Pad 1 is connected and pad 2 is empty, as on a console with one pad.
    fn default() -> Self {
        Self {
            strobe: false,
            latched: [0; 2],
            reads: [0; 2],
            connected: [true, false],
        }
    }
}

/// Pad index for a port: $4016 is pad 0, $4017 is pad 1.
fn pad_of(port: u16) -> usize {
    usize::from(port == JOYSER1)
}

/// Builds the byte a read returns from the data bit.
fn compose(port: u16, open_bus: u8, bit: u8) -> u8 {
    let high = if port == JOYSER1 {
        PORT_TWO_HIGH_BITS
    } else {
        0
    };
    (open_bus & !0x03) | high | bit
}

impl SerialPads {
    /// Handles a write to $4016. Only bit 0 is used.
    pub fn write_strobe(&mut self, value: u8, buttons: [u16; 4]) {
        self.strobe = (value & 0x01) != 0;
        if self.strobe {
            self.latched = [buttons[0] & PAD_MASK, buttons[1] & PAD_MASK];
            self.reads = [0, 0];
        }
    }

    /// Marks a pad as plugged in or empty. Pad 0 is the $4016 port and pad 1
    /// the $4017 port. Returns false when `pad` is out of range.
    pub fn set_connected(&mut self, pad: usize, connected: bool) -> bool {
        if let Some(slot) = self.connected.get_mut(pad) {
            *slot = connected;
            return true;
        }
        false
    }

    /// Auto-read at vblank, as snes9x's S9xDoAutoJoypad does: both pads latch
    /// and the strobe goes low. A connected pad is set to 16 reads, so later
    /// reads see the 1s. An empty pad keeps its count. ASSUMPTION: timing at
    /// vblank start; from snes9x controls.cpp, not checked on hardware.
    pub fn auto_read(&mut self, buttons: [u16; 4]) {
        self.strobe = false;
        self.latched = [buttons[0] & PAD_MASK, buttons[1] & PAD_MASK];
        for (count, &plugged) in self.reads.iter_mut().zip(self.connected.iter()) {
            if plugged {
                *count = DATA_BITS;
            }
        }
    }

    /// The data bit the next read on this pad would return. Does not advance.
    fn next_bit(&self, pad: usize, buttons: [u16; 4]) -> u8 {
        if !self.connected[pad] {
            return 0;
        }
        if self.strobe {
            return ((buttons[pad] & PAD_MASK) >> 15) as u8;
        }
        let count = self.reads[pad];
        if count >= DATA_BITS {
            return 1;
        }
        ((self.latched[pad] >> (15 - count)) & 0x01) as u8
    }

    /// Reads one data bit on a port and advances that pad's count.
    pub fn read(&mut self, port: u16, open_bus: u8, buttons: [u16; 4]) -> u8 {
        let pad = pad_of(port);
        let bit = self.next_bit(pad, buttons);
        if !self.strobe && self.reads[pad] < DATA_BITS {
            self.reads[pad] += 1;
        }
        compose(port, open_bus, bit)
    }

    /// The byte a read on this port would return now. Does not advance.
    pub fn peek(&self, port: u16, open_bus: u8, buttons: [u16; 4]) -> u8 {
        compose(port, open_bus, self.next_bit(pad_of(port), buttons))
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.put_bool(self.strobe);
        w.put_u16(self.latched[0]);
        w.put_u16(self.latched[1]);
        w.put_u8(self.reads[0]);
        w.put_u8(self.reads[1]);
        w.put_bool(self.connected[0]);
        w.put_bool(self.connected[1]);
    }

    /// Reads a saved block into a new value. The caller swaps it in only after
    /// the whole save has parsed.
    pub fn parse(r: &mut StateReader) -> Result<Self, StateError> {
        let strobe = r.get_bool()?;
        let latched = [r.get_u16()?, r.get_u16()?];
        let reads = [r.get_u8()?, r.get_u8()?];
        let connected = [r.get_bool()?, r.get_bool()?];
        if reads.iter().any(|&count| count > DATA_BITS) {
            return Err(StateError::BadValue);
        }
        Ok(Self {
            strobe,
            latched,
            reads,
            connected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strobes high, then low, so the buttons are latched.
    fn latch(pads: &mut SerialPads, buttons: [u16; 4]) {
        pads.write_strobe(1, buttons);
        pads.write_strobe(0, buttons);
    }

    /// Reads 16 bits from a port, first bit highest.
    fn read_word(pads: &mut SerialPads, port: u16, buttons: [u16; 4]) -> u16 {
        let mut word = 0u16;
        for _ in 0..16 {
            word = (word << 1) | u16::from(pads.read(port, 0, buttons) & 0x01);
        }
        word
    }

    #[test]
    fn strobe_high_returns_b_without_advancing() {
        let buttons: [u16; 4] = [0x8000, 0, 0, 0];
        let mut pads = SerialPads::default();
        pads.write_strobe(1, buttons);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
        pads.write_strobe(0, buttons);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1); // B, the first bit
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 0); // Y, the second bit
    }

    #[test]
    fn sixteen_bits_come_out_in_register_order() {
        // Start (bit 12), A (bit 7) and R (bit 4).
        let word: u16 = (1 << 12) | (1 << 7) | (1 << 4);
        let buttons: [u16; 4] = [word, 0, 0, 0];
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        assert_eq!(read_word(&mut pads, JOYSER0, buttons), word);
    }

    #[test]
    fn bits_three_to_zero_read_as_zero() {
        let buttons: [u16; 4] = [0x000F, 0, 0, 0];
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        assert_eq!(read_word(&mut pads, JOYSER0, buttons), 0);
    }

    #[test]
    fn after_sixteen_reads_the_line_reads_one() {
        let buttons: [u16; 4] = [0; 4];
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        for _ in 0..16 {
            pads.read(JOYSER0, 0, buttons);
        }
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
    }

    #[test]
    fn a_new_strobe_restarts_the_count() {
        let buttons: [u16; 4] = [0x8000, 0, 0, 0];
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        pads.read(JOYSER0, 0, buttons);
        pads.read(JOYSER0, 0, buttons);
        latch(&mut pads, buttons);
        // Without the restart, the third read would be bit 13 (Select), which is 0.
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
    }

    #[test]
    fn latched_state_ignores_changes_after_the_strobe_falls() {
        let mut pads = SerialPads::default();
        latch(&mut pads, [0x8000, 0, 0, 0]);
        assert_eq!(read_word(&mut pads, JOYSER0, [0; 4]), 0x8000);
    }

    #[test]
    fn port_4017_reads_pad_two() {
        let buttons: [u16; 4] = [0, 0x4000, 0, 0]; // pad 2, Y
        let mut pads = SerialPads::default();
        assert!(pads.set_connected(1, true));
        latch(&mut pads, buttons);
        assert_eq!(read_word(&mut pads, JOYSER1, buttons), 0x4000);
    }

    #[test]
    fn empty_pad_two_reads_zero_forever() {
        let buttons: [u16; 4] = [0, 0x4000, 0, 0]; // pad 2 holds Y, but is empty
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        assert_eq!(read_word(&mut pads, JOYSER1, buttons), 0);
        // Past the 16th read an empty pad still reads 0, where a connected pad reads 1.
        assert_eq!(pads.read(JOYSER1, 0, buttons) & 1, 0);
    }

    #[test]
    fn connected_pad_two_reads_ones_after_sixteen() {
        let buttons: [u16; 4] = [0, 0x4000, 0, 0];
        let mut pads = SerialPads::default();
        assert!(pads.set_connected(1, true));
        latch(&mut pads, buttons);
        assert_eq!(read_word(&mut pads, JOYSER1, buttons), 0x4000);
        assert_eq!(pads.read(JOYSER1, 0, buttons) & 1, 1);
    }

    #[test]
    fn set_connected_rejects_pads_past_two() {
        let mut pads = SerialPads::default();
        assert!(!pads.set_connected(2, true));
    }

    #[test]
    fn port_4016_keeps_open_bus_and_clears_bit_one() {
        let buttons: [u16; 4] = [0x8000, 0, 0, 0];
        let mut pads = SerialPads::default();
        pads.write_strobe(1, buttons);
        // Open bus all ones, B held: bits 7-2 open, bit 1 clear, bit 0 set.
        assert_eq!(pads.peek(JOYSER0, 0xFF, buttons), 0xFD);
        // Strobe still high, B not held, open bus zero: every bit is 0.
        assert_eq!(pads.peek(JOYSER0, 0x00, [0; 4]), 0x00);
    }

    #[test]
    fn port_4017_sets_bits_four_to_two() {
        let pads = SerialPads::default();
        assert_eq!(pads.peek(JOYSER1, 0x00, [0; 4]), 0x1C);
    }

    #[test]
    fn auto_read_sets_pad_one_and_leaves_empty_pad_two_alone() {
        let buttons: [u16; 4] = [0x8000, 0x4000, 0, 0];
        let mut pads = SerialPads::default();
        pads.auto_read(buttons);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
        assert_eq!(pads.read(JOYSER0, 0, buttons) & 1, 1);
        // Pad 2 was empty, so its count was not set to 16. Once it is plugged
        // in, the first bit is bit 15 (clear) and the second is Y (set).
        assert!(pads.set_connected(1, true));
        assert_eq!(pads.read(JOYSER1, 0, buttons) & 1, 0);
        assert_eq!(pads.read(JOYSER1, 0, buttons) & 1, 1);
    }

    #[test]
    fn save_and_parse_round_trip() {
        let buttons: [u16; 4] = [0xA5C0, 0x1230, 0, 0];
        let mut pads = SerialPads::default();
        latch(&mut pads, buttons);
        pads.read(JOYSER0, 0, buttons);
        pads.read(JOYSER0, 0, buttons);
        let mut w = StateWriter::new();
        pads.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(SerialPads::parse(&mut r), Ok(pads));
    }

    #[test]
    fn connection_flags_survive_save_and_parse() {
        let mut pads = SerialPads::default();
        assert!(pads.set_connected(1, true));
        let mut w = StateWriter::new();
        pads.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(SerialPads::parse(&mut r), Ok(pads));
    }

    #[test]
    fn parse_rejects_counts_past_sixteen() {
        let mut w = StateWriter::new();
        w.put_bool(false);
        w.put_u16(0);
        w.put_u16(0);
        w.put_u8(17);
        w.put_u8(0);
        w.put_bool(true);
        w.put_bool(false);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(SerialPads::parse(&mut r), Err(StateError::BadValue));
    }
}
