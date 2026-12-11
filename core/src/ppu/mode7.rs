//! Mode 7: registers, the live multiply, and the plane fetch (milestones 7g-i
//! and 7g-ii). Composition into the line is in `render.rs`.
//!
//! Registers. $211B-$2120 (A, B, C, D, centre X, centre Y) share one latch:
//! each write takes the latch as its low byte and the written byte as its
//! high byte, then becomes the latch. $210D and $210E also set the mode 7
//! offsets from that latch and become it (snes9x ppu.cpp L462-504, L574-577).
//! M7SEL ($211A) has no latch of its own; the renderer reads it from the
//! register file.
//!
//! Fetch. Follows snes9x tileimpl.h DrawTileNormal::Draw (L537-633) and the
//! CLIP_10_BIT_SIGNED macro (L509). The values are read when the line is drawn.
//! snes9x captures them per output row (gfx.cpp L271-296); the two agree unless
//! a register changes between that capture and the draw. ASSUMPTION.

use super::{BG1HOFS, BG1VOFS, M7A, M7B, M7C, M7D, M7X, M7Y};
use crate::state::{StateError, StateReader, StateWriter};

/// Columns in one output line. Equal to LINE_WIDTH in render.rs.
const LINE_WIDTH: usize = 256;

/// M7SEL bit 0: horizontal flip. Bit 1: vertical flip. Bits 7-6: repeat.
const M7SEL_HFLIP: u8 = 0x01;
const M7SEL_VFLIP: u8 = 0x02;

/// Mode 7 values as the CPU wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mode7 {
    latch: u8,
    a: i16,
    b: i16,
    c: i16,
    d: i16,
    centre_x: i16,
    centre_y: i16,
    h_offset: i16,
    v_offset: i16,
}

impl Mode7 {
    /// $211B-$2120: the latch becomes the low byte, `value` the high byte,
    /// and `value` becomes the latch.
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

    /// $210D and $210E: the mode 7 offsets, through the same latch.
    pub fn write_offset(&mut self, addr: u16, value: u8) {
        let word = i16::from_le_bytes([self.latch, value]);
        match addr {
            BG1HOFS => self.h_offset = word,
            BG1VOFS => self.v_offset = word,
            _ => return,
        }
        self.latch = value;
    }

    /// $2134-$2136: signed A times the high byte of B (snes9x MatrixB >> 8).
    pub fn product(&self) -> i32 {
        i32::from(self.a) * i32::from(self.b >> 8)
    }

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
        Ok(Self {
            latch,
            a: words[0],
            b: words[1],
            c: words[2],
            d: words[3],
            centre_x: words[4],
            centre_y: words[5],
            h_offset: words[6],
            v_offset: words[7],
        })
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

    /// One output row of the plane: the colour index per column, or None where
    /// the pixel is transparent (index 0, or outside the map in a clipping
    /// repeat mode). `select` is the M7SEL byte; `line` is the output row.
    pub fn row(&self, vram: &[u8], select: u8, line: usize) -> [Option<u8>; LINE_WIDTH] {
        let hflip = (select & M7SEL_HFLIP) != 0;
        let vflip = (select & M7SEL_VFLIP) != 0;
        // Repeat is bits 7-6. Value 1 behaves as 0 (ppu.cpp L561-570).
        let repeat = match select >> 6 {
            1 => 0,
            mode => mode,
        };

        let a = i32::from(self.a);
        let b = i32::from(self.b);
        let c = i32::from(self.c);
        let d = i32::from(self.d);
        let centre_x = sign13(self.centre_x);
        let centre_y = sign13(self.centre_y);
        let h_offset = sign13(self.h_offset);
        let v_offset = sign13(self.v_offset);

        // The BG line offset applies to the source row (tileimpl.h L569-572,
        // L699-702): output row + 1, or mirrored from 255 when flipped.
        let next = line as i32 + 1;
        let start_y = if vflip { 255 - next } else { next };

        let yy = clip10(v_offset - centre_y);
        let bb = ((b * start_y) & !63) + ((b * yy) & !63) + (centre_x << 8);
        let dd = ((d * start_y) & !63) + ((d * yy) & !63) + (centre_y << 8);

        let (start_x, step_a, step_c) = if hflip { (255, -a, -c) } else { (0, a, c) };
        let xx = clip10(h_offset - centre_x);
        let mut run_x = a * start_x + ((a * xx) & !63);
        let mut run_y = c * start_x + ((c * xx) & !63);

        let mut out = [None; LINE_WIDTH];
        for slot in &mut out {
            let sx = (run_x + bb) >> 8;
            let sy = (run_y + dd) >> 8;
            *slot = fetch(vram, repeat, sx, sy).filter(|&index| index != 0);
            run_x += step_a;
            run_y += step_c;
        }
        out
    }
}

/// Pixel for a source position. Clipping repeat modes leave the position
/// unmasked, so positions outside the 1024-pixel map are detected here.
fn fetch(vram: &[u8], repeat: u8, x: i32, y: i32) -> Option<u8> {
    if repeat == 0 {
        return Some(map_pixel(vram, (x & 0x3FF) as usize, (y & 0x3FF) as usize));
    }
    if ((x | y) & !0x3FF) == 0 {
        return Some(map_pixel(vram, x as usize, y as usize));
    }
    if repeat == 3 {
        // Repeat mode 3: outside the map, use tile 0 (tileimpl.h L611-632).
        return Some(pixel_in_tile(vram, 0, (x & 7) as usize, (y & 7) as usize));
    }
    None
}

/// Pixel at map position (x, y), both in 0..1024. The map byte at an even
/// address gives the tile number.
fn map_pixel(vram: &[u8], x: usize, y: usize) -> u8 {
    let map = ((y & !7) << 5) + ((x >> 2) & !1);
    let tile = usize::from(vram[map & 0xFFFF]);
    pixel_in_tile(vram, tile, x, y)
}

/// One pixel of an 8bpp tile. Tile data starts at VRAM byte 1 and each tile
/// is 128 bytes; pixel bytes are the odd bytes (snes9x VRAM1 = VRAM + 1).
fn pixel_in_tile(vram: &[u8], tile: usize, x: usize, y: usize) -> u8 {
    let at = 1 + (tile << 7) + ((y & 7) << 4) + ((x & 7) << 1);
    vram[at & 0xFFFF]
}

/// Sign-extends a 13-bit register value (snes9x uses (v << 19) >> 19).
fn sign13(value: i16) -> i32 {
    (i32::from(value) << 19) >> 19
}

/// snes9x CLIP_10_BIT_SIGNED: bit 13 set ORs in the high bits; otherwise the
/// low 10 bits are kept.
fn clip10(value: i32) -> i32 {
    if (value & 0x2000) != 0 {
        value | !0x3FF
    } else {
        value & 0x3FF
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{StateReader, StateWriter};

    /// Mode 7 with an identity matrix (A = D = 1.0 in 8.8 form).
    fn identity() -> Mode7 {
        Mode7 {
            a: 0x0100,
            d: 0x0100,
            ..Mode7::default()
        }
    }

    /// Writes one 8bpp pixel of `tile` at (x, y) within the tile.
    fn put_pixel(vram: &mut [u8], tile: usize, x: usize, y: usize, colour: u8) {
        vram[1 + (tile << 7) + (y << 4) + (x << 1)] = colour;
    }

    /// Writes the tile number of map cell (cell_x, cell_y).
    fn put_cell(vram: &mut [u8], cell_x: usize, cell_y: usize, tile: u8) {
        vram[cell_y * 256 + cell_x * 2] = tile;
    }

    #[test]
    fn matrix_writes_join_the_new_byte_high_and_the_latch_low() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0x34);
        m.write_matrix(M7A, 0x12);
        assert_eq!(m.a, 0x1234);
        assert_eq!(m.latch, 0x12);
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
        m.write_matrix(M7A, 0x55);
        m.write_offset(BG1HOFS, 0x01);
        m.write_offset(BG1VOFS, 0x02);
        assert_eq!((m.h_offset, m.v_offset), (0x0155, 0x0201));
        assert_eq!(m.latch, 0x02);
    }

    #[test]
    fn scroll_and_matrix_writes_share_one_latch() {
        let mut m = Mode7::default();
        m.write_offset(BG1VOFS, 0x7F);
        m.write_matrix(M7B, 0x00);
        assert_eq!(m.b, 0x007F);
    }

    #[test]
    fn product_uses_the_high_byte_of_b_as_a_signed_multiplier() {
        let m = Mode7 {
            a: -2,
            b: 0x0300,
            ..Mode7::default()
        };
        assert_eq!(m.product(), -6);
    }

    #[test]
    fn product_follows_each_register_write() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0x55);
        m.write_matrix(M7A, 0x01);
        m.write_matrix(M7B, 0x00);
        m.write_matrix(M7B, 0x02);
        assert_eq!(m.product(), 0x0155 * 2);
        m.write_matrix(M7B, 0x01);
        assert_eq!(m.product(), 0x0155);
    }

    #[test]
    fn mode7_state_round_trips() {
        let mut m = Mode7::default();
        m.write_matrix(M7A, 0x34);
        m.write_matrix(M7A, 0x12);
        m.write_matrix(M7D, 0xFE);
        m.write_offset(BG1VOFS, 0x03);
        let mut w = StateWriter::new();
        m.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let Ok(loaded) = Mode7::parse(&mut r) else {
            panic!("saved mode 7 state should parse");
        };
        assert_eq!(loaded, m);
    }

    #[test]
    fn sign13_keeps_thirteen_bits_and_extends_the_sign() {
        assert_eq!(sign13(0x0FFF), 4095);
        assert_eq!(sign13(0x1000), -4096);
        assert_eq!(sign13(0x1FFF), -1);
    }

    #[test]
    fn clip10_follows_the_snes9x_macro() {
        assert_eq!(clip10(0x1FF), 0x1FF);
        assert_eq!(clip10(0x400), 0);
        assert_eq!(clip10(0x2000), -1024);
    }

    #[test]
    fn identity_maps_each_row_to_the_next_source_line() {
        let mut vram = vec![0u8; 0x10000];
        put_cell(&mut vram, 0, 0, 1);
        put_pixel(&mut vram, 1, 0, 1, 0x42);
        let row = identity().row(&vram, 0x00, 0);
        assert_eq!(row[0], Some(0x42));
        assert_eq!(row[1], None);
        assert_eq!(identity().row(&vram, 0x00, 1)[0], None);
    }

    #[test]
    fn matrix_a_of_two_samples_every_second_column() {
        let mut m = identity();
        m.a = 0x0200;
        let mut vram = vec![0u8; 0x10000];
        put_cell(&mut vram, 0, 0, 1);
        put_pixel(&mut vram, 1, 2, 1, 0x33);
        let row = m.row(&vram, 0x00, 0);
        assert_eq!(row[0], None);
        assert_eq!(row[1], Some(0x33));
    }

    #[test]
    fn horizontal_flip_reads_the_source_from_the_right() {
        let mut vram = vec![0u8; 0x10000];
        put_cell(&mut vram, 31, 0, 1);
        put_pixel(&mut vram, 1, 7, 1, 0x44);
        let row = identity().row(&vram, 0x01, 0);
        assert_eq!(row[0], Some(0x44));
        assert_eq!(row[255], None);
    }

    #[test]
    fn vertical_flip_mirrors_the_source_row() {
        // Output row 0 with V-flip reads source row 255 - 1 = 254.
        let mut vram = vec![0u8; 0x10000];
        put_cell(&mut vram, 0, 31, 1);
        put_pixel(&mut vram, 1, 0, 6, 0x55);
        assert_eq!(identity().row(&vram, 0x02, 0)[0], Some(0x55));
    }

    #[test]
    fn repeat_modes_treat_positions_past_the_map_differently() {
        // With centre X 1100 and H offset 1500, column 0 maps to source X 1500.
        let mut m = identity();
        m.h_offset = 1500;
        m.centre_x = 1100;
        let mut vram = vec![0u8; 0x10000];
        // Wrap: 1500 & 1023 = 476, which is map cell 59, column 4.
        put_cell(&mut vram, 59, 0, 2);
        put_pixel(&mut vram, 2, 4, 1, 0x66);
        // Repeat 3 reads tile 0 at column 4, row 1.
        put_pixel(&mut vram, 0, 4, 1, 0x77);
        assert_eq!(m.row(&vram, 0x00, 0)[0], Some(0x66));
        // Value 1 in bits 7-6 is the same as wrap.
        assert_eq!(m.row(&vram, 0x40, 0)[0], Some(0x66));
        // Repeat 2: transparent outside the map.
        assert_eq!(m.row(&vram, 0x80, 0)[0], None);
        // Repeat 3: tile 0.
        assert_eq!(m.row(&vram, 0xC0, 0)[0], Some(0x77));
    }
}
