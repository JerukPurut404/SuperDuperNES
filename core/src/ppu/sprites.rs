//! Sprite (OBJ) decoding and line coverage (milestone 7e, part 1).
//!
//! This part decodes OAM entries and works out which screen lines each sprite
//! covers. It draws nothing yet. Drawing, sprite priority and the per-line
//! limits come in part 2.
//!
//! Every rule marked ASSUMPTION is also listed in RUST-NOTES.md.

/// Sprites in OAM. The low table holds four bytes per sprite.
pub const SPRITE_COUNT: usize = 128;
/// The high table starts after the 512-byte low table.
const HIGH_TABLE: usize = 0x200;

/// (small, large) width and height in pixels for each OBSEL size select
/// (bits 7-5). Two excerpts agree: Anomie's regs.txt and FullSNES.
const SIZE_TABLE: [[(usize, usize); 2]; 8] = [
    [(8, 8), (16, 16)],
    [(8, 8), (32, 32)],
    [(8, 8), (64, 64)],
    [(16, 16), (32, 32)],
    [(16, 16), (64, 64)],
    [(32, 32), (64, 64)],
    [(16, 32), (32, 64)],
    [(16, 32), (32, 32)],
];

/// One OAM entry, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sprite {
    /// Signed 9-bit X: -256 to 255.
    pub x: i16,
    /// Raw Y byte. The top line is this value, with no offset (ASSUMPTION).
    pub y: u8,
    /// 9-bit tile number. Attribute bit 0 is tile bit 8.
    pub tile: u16,
    pub hflip: bool,
    pub vflip: bool,
    /// 0-3, from attribute bits 5-4.
    pub priority: u8,
    /// 0-7, from attribute bits 3-1. ASSUMPTION: OBJ palettes start at CGRAM
    /// 128, 16 colours each. The excerpts do not state the base.
    pub palette: u8,
    /// True when the size select picks the large size.
    pub large: bool,
}

/// OBSEL ($2101) bits 7-5.
pub fn size_select(obsel: u8) -> u8 {
    obsel >> 5
}

/// Width and height in pixels for a size select and the small or large flag.
pub fn size_of(select: u8, large: bool) -> (usize, usize) {
    SIZE_TABLE[usize::from(select & 0x07)][usize::from(large)]
}

/// Decodes OAM entry `index` (0-127). The low table gives X low byte, Y,
/// tile and attributes. The high table gives X bit 8 and the size flag, two
/// bits per sprite, four sprites per byte.
pub fn decode(oam: &[u8], index: usize) -> Sprite {
    debug_assert!(index < SPRITE_COUNT, "sprite {index} is out of range");
    let low = index * 4;
    let attr = oam[low + 3];
    let high = (oam[HIGH_TABLE + index / 4] >> ((index % 4) * 2)) & 0x03;
    let x = i16::from(oam[low]) | (i16::from(high & 0x01) << 8);
    Sprite {
        x: if x >= 256 { x - 512 } else { x },
        y: oam[low + 1],
        tile: u16::from(oam[low + 2]) | (u16::from(attr & 0x01) << 8),
        hflip: (attr & 0x40) != 0,
        vflip: (attr & 0x80) != 0,
        priority: (attr >> 4) & 0x03,
        palette: (attr >> 1) & 0x07,
        large: (high & 0x02) != 0,
    }
}

/// The sprite row drawn on `line`, counted from the top, or None when the
/// sprite does not cover that line. ASSUMPTION: the top line is Y, and Y
/// wraps at 256, so a sprite past line 255 continues at line 0.
pub fn row_on_line(sprite: &Sprite, select: u8, line: usize) -> Option<usize> {
    let (_, height) = size_of(select, sprite.large);
    let row = (line + 256 - usize::from(sprite.y)) % 256;
    (row < height).then_some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OAM_LEN: usize = 0x220;

    fn oam_with(writes: &[(usize, u8)]) -> Vec<u8> {
        let mut oam = vec![0u8; OAM_LEN];
        for &(at, value) in writes {
            oam[at] = value;
        }
        oam
    }

    fn sprite(y: u8, large: bool) -> Sprite {
        Sprite {
            x: 0,
            y,
            tile: 0,
            hflip: false,
            vflip: false,
            priority: 0,
            palette: 0,
            large,
        }
    }

    #[test]
    fn size_select_reads_obsel_bits_7_to_5() {
        assert_eq!(size_select(0x00), 0);
        assert_eq!(size_select(0x20), 1);
        assert_eq!(size_select(0xE3), 7);
    }

    #[test]
    fn size_table_pairs_small_and_large() {
        assert_eq!(size_of(0, false), (8, 8));
        assert_eq!(size_of(0, true), (16, 16));
        assert_eq!(size_of(6, false), (16, 32));
        assert_eq!(size_of(6, true), (32, 64));
        assert_eq!(size_of(7, true), (32, 32));
    }

    #[test]
    fn oam_low_table_fields_decode() {
        // X 52, Y 32, tile $56 with the name bit set, both flips, priority 2,
        // palette 5.
        let oam = oam_with(&[(0, 0x34), (1, 0x20), (2, 0x56), (3, 0xEB)]);
        let s = decode(&oam, 0);
        assert_eq!(s.x, 52);
        assert_eq!(s.y, 0x20);
        assert_eq!(s.tile, 0x156);
        assert!(s.hflip);
        assert!(s.vflip);
        assert_eq!(s.priority, 2);
        assert_eq!(s.palette, 5);
        assert!(!s.large);
    }

    #[test]
    fn high_table_supplies_x_bit_8_and_size_for_sprite_5() {
        // Sprite 5 uses bits 3-2 of byte $0201: bit 2 is X bit 8, bit 3 is
        // the size flag. X low $F0 with bit 8 is 496, which is -16.
        let oam = oam_with(&[(5 * 4, 0xF0), (0x201, 0x0C)]);
        let s = decode(&oam, 5);
        assert_eq!(s.x, -16);
        assert!(s.large);
    }

    #[test]
    fn high_table_packs_four_sprites_per_byte() {
        // Byte $0200 holds sprites 0-3, two bits each. Sprite 0 gets X bit 8
        // (bit 0). Sprite 3 gets the size flag (bit 7).
        let oam = oam_with(&[(0x200, 0x81)]);
        assert_eq!(decode(&oam, 0).x, -256);
        assert!(!decode(&oam, 0).large);
        assert!(!decode(&oam, 2).large);
        assert!(decode(&oam, 3).large);
    }

    #[test]
    fn x_is_a_signed_nine_bit_value() {
        let mut oam = oam_with(&[(0, 0xFF)]);
        assert_eq!(decode(&oam, 0).x, 255);
        oam[0x200] = 0x01;
        assert_eq!(decode(&oam, 0).x, -1);
    }

    #[test]
    fn top_line_is_y() {
        let s = sprite(10, false);
        assert_eq!(row_on_line(&s, 0, 9), None);
        assert_eq!(row_on_line(&s, 0, 10), Some(0));
        assert_eq!(row_on_line(&s, 0, 17), Some(7));
        assert_eq!(row_on_line(&s, 0, 18), None);
    }

    #[test]
    fn row_index_counts_from_the_top_line() {
        // Select 0, large: 16x16.
        let s = sprite(10, true);
        assert_eq!(row_on_line(&s, 0, 12), Some(2));
        assert_eq!(row_on_line(&s, 0, 25), Some(15));
        assert_eq!(row_on_line(&s, 0, 26), None);
    }

    #[test]
    fn a_32_line_sprite_at_y_224_is_off_screen() {
        // Select 1, large: 32x32. It covers lines 224-255, which are below the
        // 224 visible lines, and it does not wrap to line 0.
        let s = sprite(224, true);
        assert_eq!(row_on_line(&s, 1, 224), Some(0));
        assert_eq!(row_on_line(&s, 1, 255), Some(31));
        assert_eq!(row_on_line(&s, 1, 0), None);
        assert!((0..224).all(|line| row_on_line(&s, 1, line).is_none()));
    }

    #[test]
    fn sprites_wrap_past_line_255() {
        // Y 255, 8 tall: row 0 is on line 255, and rows 1-7 are on lines 0-6.
        let s = sprite(255, false);
        assert_eq!(row_on_line(&s, 0, 255), Some(0));
        assert_eq!(row_on_line(&s, 0, 0), Some(1));
        assert_eq!(row_on_line(&s, 0, 6), Some(7));
        assert_eq!(row_on_line(&s, 0, 7), None);
        // Y 250, 16 tall: rows 0-5 on lines 250-255, rows 6-15 on lines 0-9.
        let s = sprite(250, true);
        assert_eq!(row_on_line(&s, 0, 250), Some(0));
        assert_eq!(row_on_line(&s, 0, 255), Some(5));
        assert_eq!(row_on_line(&s, 0, 0), Some(6));
        assert_eq!(row_on_line(&s, 0, 9), Some(15));
        assert_eq!(row_on_line(&s, 0, 10), None);
    }
}
