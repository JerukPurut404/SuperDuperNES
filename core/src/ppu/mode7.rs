//! Mode 7 registers and the 16 x 8 multiplier (milestone 7g-i).
//!
//! This step stores what the CPU writes to $210D-$210E and $211B-$2120, and
//! computes the $2134-$2136 product from the current registers on every read.
//! Rendering (7g-ii, 7g-iii) is not here yet.
//!
//! Every rule marked ASSUMPTION is also listed in RUST-NOTES.md.

use super::{BG1HOFS, BG1VOFS, M7A, M7B, M7C, M7D, M7X, M7Y};
use crate::state::{StateError, StateReader, StateWriter};

/// Mode 7 state. Eight 16-bit values share one write latch with the
/// $210D-$210E scroll writes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mode7 {
    /// Shared low byte: the previous write to $210D, $210E or $211B-$2120.
    latch: u8,
    /// $211B: matrix A, signed.
    a: i16,
    /// $211C: matrix B. Its high byte is the multiplier for $2134-$2136.
    b: i16,
    /// $211D: matrix C.
    c: i16,
    /// $211E: matrix D.
    d: i16,
    /// $211F: centre X. Only the low 13 bits are used when rendering (7g-ii).
    centre_x: i16,
    /// $2120: centre Y. Only the low 13 bits are used when rendering (7g-ii).
    centre_y: i16,
    /// $210D: horizontal offset, new byte high and latch low. Only the low
    /// 13 bits are used when rendering (7g-ii).
    h_offset: i16,
    /// $210E: vertical offset, same combination.
    v_offset: i16,
}

impl Mode7 {
    /// Writes $211B-$2120. The new byte becomes the high byte, the shared
    /// latch the low byte, and the new byte becomes the latch.
    pub fn write_matrix(&mut self, addr: u16, value: u8) {
        let word = i16::from_le_bytes([self.latch, value]);
        match addr {
            M7A => self.a = word,
            M7B => self.b = word,
            M7C => self.c = word,
            M7D => self.d = word,
            M7X => self.centre_x = word,
            M7Y => self.centre_y = word,
            _ => return,
        }
        self.latch = value;
    }

    /// Writes $210D or $210E. These also set the mode 7 offsets, from the same
    /// shared latch (snes9x ppu.cpp L462-474).
    pub fn write_offset(&mut self, addr: u16, value: u8) {
        let word = i16::from_le_bytes([self.latch, value]);
        match addr {
            BG1HOFS => self.h_offset = word,
            BG1VOFS => self.v_offset = word,
            _ => return,
        }
        self.latch = value;
    }

    /// The $2134-$2136 product: matrix A times the high byte of matrix B,
    /// both signed. Computed from the current registers, so it is never stale.
    pub fn product(&self) -> i32 {
        i32::from(self.a) * i32::from(self.b >> 8)
    }

    fn words(&self) -> [i16; 8] {
        [
            self.a,
            self.b,
            self.c,
            self.d,
            self.centre_x,
            self.centre_y,
            self.h_offset,
            self.v_offset,
        ]
    }

    /// Writes the mode 7 block: the latch, then eight 16-bit values.
    pub fn save(&self, w: &mut StateWriter) {
        w.put_u8(self.latch);
        for word in self.words() {
            w.put_u16(word as u16);
        }
    }

    pub fn parse(r: &mut StateReader) -> Result<Self, StateError> {
        let latch = r.get_u8()?;
        let mut words = [0i16; 8];
        for word in &mut words {
            *word = r.get_u16()? as i16;
        }
        let [a, b, c, d, centre_x, centre_y, h_offset, v_offset] = words;
        Ok(Mode7 {
            latch,
            a,
            b,
            c,
            d,
            centre_x,
            centre_y,
            h_offset,
            v_offset,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{StateReader, StateWriter};

    #[test]
    fn matrix_writes_join_the_new_byte_high_and_the_latch_low() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0x34);
        m.write_matrix(M7A, 0x12);
        assert_eq!(m.a, 0x1234);
        m.write_matrix(M7B, 0xFE);
        m.write_matrix(M7B, 0xFF);
        assert_eq!(m.b, -2);
    }

    #[test]
    fn c_d_and_centre_use_the_same_latch() {
        let mut m = Mode7::default();
        m.write_matrix(M7C, 0x01);
        m.write_matrix(M7D, 0x02);
        m.write_matrix(M7X, 0x03);
        m.write_matrix(M7Y, 0x04);
        assert_eq!(
            (m.c, m.d, m.centre_x, m.centre_y),
            (0x0100, 0x0201, 0x0302, 0x0403)
        );
    }

    #[test]
    fn bg1_scroll_writes_set_the_mode7_offsets_from_the_shared_latch() {
        let mut m = Mode7::default();
        m.write_offset(BG1HOFS, 0x34);
        assert_eq!(m.h_offset, 0x3400);
        m.write_offset(BG1HOFS, 0x01);
        assert_eq!(m.h_offset, 0x0134);
        m.write_offset(BG1VOFS, 0x80);
        m.write_offset(BG1VOFS, 0x00);
        assert_eq!(m.v_offset, 0x0080);
    }

    #[test]
    fn scroll_and_matrix_writes_share_one_latch() {
        let mut m = Mode7::default();
        m.write_offset(BG1HOFS, 0x55);
        m.write_matrix(M7A, 0x01);
        assert_eq!(m.a, 0x0155);
    }

    #[test]
    fn product_uses_the_high_byte_of_b_as_a_signed_multiplier() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0xFE);
        m.write_matrix(M7A, 0xFF);
        m.write_matrix(M7B, 0x03);
        assert_eq!(m.product(), -6);
    }

    #[test]
    fn product_follows_each_register_write() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0x03);
        m.write_matrix(M7A, 0x00);
        m.write_matrix(M7B, 0x02);
        assert_eq!(m.product(), 6);
        m.write_matrix(M7B, 0x05);
        assert_eq!(m.product(), 15);
    }

    #[test]
    fn mode7_state_round_trips() {
        let mut m = Mode7::default();
        m.write_offset(BG1HOFS, 0x12);
        m.write_matrix(M7A, 0x34);
        m.write_matrix(M7B, 0xFD);
        m.write_matrix(M7C, 0x80);
        m.write_matrix(M7D, 0x7F);
        m.write_matrix(M7X, 0x9A);
        m.write_matrix(M7Y, 0x01);
        m.write_offset(BG1VOFS, 0xC3);
        let mut w = StateWriter::new();
        m.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let loaded = match Mode7::parse(&mut r) {
            Ok(value) => value,
            Err(_) => panic!("saved mode 7 state should parse"),
        };
        assert_eq!(loaded, m);
    }
}
