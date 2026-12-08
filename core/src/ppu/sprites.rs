//! Sprite (OBJ) decoding, line selection and tile addressing (milestone 7e).
//!
//! Part 1 decoded OAM and worked out which lines a sprite covers. Part 2a adds
//! the per-line selection with its limits, the tile addressing from OBSEL, and
//! the flip arithmetic. Selection follows snes9x's normal path (gfx.cpp
//! SetupOBJ and DrawOBJS). These are pure functions over OAM bytes and register
//! values. Reading sprite pixels and drawing them is in `render.rs`.
//!
//! Every rule marked ASSUMPTION is also listed in RUST-NOTES.md.

/// Sprites in OAM. The low table holds four bytes per sprite.
pub const SPRITE_COUNT: usize = 128;

/// The high table starts after the 512-byte low table.
const HIGH_TABLE: usize = 0x200;

/// Sprites that may be listed on one line (range limit). snes9x SetupOBJ
/// (gfx.cpp L571, L620).
pub const MAX_PER_LINE: usize = 32;

/// Eight-pixel slices that may be drawn on one line (time limit). snes9x
/// Settings.MaxSpriteTilesPerLine, default 34 (snes9x.cpp L304). ASSUMPTION
/// that the hardware limit is the same value.
pub const MAX_SLICES: usize = 34;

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

/// Horizontal gate and clipped slice count, snes9x SetupOBJ normal path
/// (gfx.cpp L602-613). Returns None when the sprite is off screen horizontally.
/// X -256 is read as 0 (L603-604).
fn visible_slices(x: i16, width: usize) -> Option<usize> {
    let hpos = if x == -256 { 0 } else { i32::from(x) };
    let w = i32::try_from(width).unwrap_or(i32::MAX);
    if hpos <= -w || hpos > 256 {
        return None;
    }
    let slices = if hpos < 0 {
        (w + hpos + 7) >> 3
    } else if hpos + w > 255 {
        (256 - hpos + 7) >> 3
    } else {
        w >> 3
    };
    Some(slices as usize)
}

/// The sprites kept for one line, in OAM order, and the two overflow flags
/// (STAT77 bit 6 and bit 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSprites {
    /// OAM indices of the sprites drawn on this line, in OAM order. Only the
    /// first `count` are valid. Sprites skipped by the slice budget are not
    /// here.
    pub indices: [u8; MAX_PER_LINE],
    pub count: usize,
    /// True when a 33rd on-screen sprite is in range (STAT77 bit 6).
    pub range_over: bool,
    /// True when the listed sprites use more than 34 slices (STAT77 bit 7).
    pub time_over: bool,
}

/// Works out which sprites are drawn on `line` and which overflow flags it sets.
///
/// Follows snes9x's normal path. Sprites are visited in OAM order. Only sprites
/// on screen horizontally are listed, and only they count toward the range
/// limit of 32 (ASSUMPTION: snes9x behaviour, not checked on hardware).
/// The time flag is set when the listed sprites use more than 34 slices.
/// Drawing skips leading sprites until the rest fit: a sprite is drawn only
/// when the slices of the listed sprites after it sum to less than 34
/// (snes9x DrawOBJS, gfx.cpp L762-771).
pub fn sprites_on_line(oam: &[u8], select: u8, line: usize) -> LineSprites {
    let mut out = LineSprites {
        indices: [0; MAX_PER_LINE],
        count: 0,
        range_over: false,
        time_over: false,
    };
    let mut listed = [0u8; MAX_PER_LINE];
    let mut costs = [0u8; MAX_PER_LINE];
    let mut listed_count = 0;
    for index in 0..SPRITE_COUNT {
        let sprite = decode(oam, index);
        if row_on_line(&sprite, select, line).is_none() {
            continue;
        }
        let (width, _) = size_of(select, sprite.large);
        let Some(slices) = visible_slices(sprite.x, width) else {
            continue;
        };
        if listed_count == MAX_PER_LINE {
            out.range_over = true;
            break;
        }
        listed[listed_count] = index as u8;
        costs[listed_count] = slices as u8;
        listed_count += 1;
    }
    let total: usize = costs[..listed_count]
        .iter()
        .map(|&cost| usize::from(cost))
        .sum();
    out.time_over = total > MAX_SLICES;
    let mut remaining = total;
    for (&index, &cost) in listed.iter().zip(costs.iter()).take(listed_count) {
        remaining -= usize::from(cost);
        if remaining < MAX_SLICES {
            out.indices[out.count] = index;
            out.count += 1;
        }
    }
    out
}

/// Tile number of the 8x8 part at (`part_x`, `part_y`) of a sprite whose first
/// tile is `tile`. Parts step across the 16-tile row and wrap inside it. Bit 8
/// and the row of the first tile are kept. ASSUMPTION.
pub fn part_tile(tile: u16, part_x: usize, part_y: usize) -> u16 {
    let t = usize::from(tile & 0x1FF);
    let col = ((t & 0x0F) + part_x) & 0x0F;
    let row = (((t >> 4) & 0x0F) + part_y) & 0x0F;
    (t & 0x100 | (row << 4) | col) as u16
}

/// VRAM byte address of OBJ tile `tile` (9 bits), from OBSEL ($2101).
/// Bits 2-0 give the name base in 16 KB steps. Tiles 000h-0FFh start at the
/// base. Tiles 100h-1FFh follow 8 KB later, plus the name gap from bits 4-3
/// in 8 KB steps (linear, as the excerpt's "8K-byte steps" says). The result
/// wraps in 64 KB of VRAM. ASSUMPTION for the wrap.
pub fn tile_address(obsel: u8, tile: u16) -> usize {
    let base = usize::from(obsel & 0x07) << 14;
    let gap = usize::from((obsel >> 3) & 0x03) << 13;
    let t = usize::from(tile & 0x1FF);
    let offset = if t < 0x100 {
        t * 32
    } else {
        0x2000 + gap + (t - 0x100) * 32
    };
    (base + offset) & 0xFFFF
}

/// Which 8x8 part of a sprite, and which pixel inside it, shows at an on-screen
/// offset. `col` and `row` count from the sprite's top-left as drawn, in
/// pixels. Flips apply over the whole sprite before the split into parts, so
/// a flipped 16x16 sprite also reverses the order of its parts. ASSUMPTION.
/// Returns (part_x, part_y, fine_x, fine_y).
pub fn part_position(
    hflip: bool,
    vflip: bool,
    width: usize,
    height: usize,
    col: usize,
    row: usize,
) -> (usize, usize, usize, usize) {
    debug_assert!(col < width && row < height, "offset outside the sprite");
    let col = if hflip { width - 1 - col } else { col };
    let row = if vflip { height - 1 - row } else { row };
    (col / 8, row / 8, col % 8, row % 8)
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

    /// OAM with sprites 0..count on line 0 at the large size. Every other
    /// sprite is off line 0.
    fn large_on_line_zero(count: usize) -> Vec<u8> {
        let mut oam = vec![0u8; OAM_LEN];
        for index in 0..SPRITE_COUNT {
            if index < count {
                oam[HIGH_TABLE + index / 4] |= 0x02 << ((index % 4) * 2);
            } else {
                oam[index * 4 + 1] = 100;
            }
        }
        oam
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

    #[test]
    fn clipped_sprites_cost_only_their_visible_slices() {
        // 16 wide, 4 pixels off the left edge: 12 visible, two slices.
        assert_eq!(visible_slices(-4, 16), Some(2));
        // 12 pixels off the left edge: 4 visible, one slice.
        assert_eq!(visible_slices(-12, 16), Some(1));
        // At X 250, a 16-wide sprite shows 6 pixels: one slice.
        assert_eq!(visible_slices(250, 16), Some(1));
        // X -256 is read as 0 (snes9x L603-604): 8 wide, one slice.
        assert_eq!(visible_slices(-256, 8), Some(1));
        // Eight pixels off the left edge of an 8-wide sprite: off screen.
        assert_eq!(visible_slices(-8, 8), None);
        assert_eq!(visible_slices(-7, 8), Some(1));
    }

    #[test]
    fn off_screen_sprites_are_not_listed_and_do_not_count() {
        // X -16 with the high bit set: a small sprite spans -16 to -9, so it is
        // off screen and is not listed. All 128 sprites are set this way, so
        // none is on screen. Zeroed entries would sit at X 0 and be listed.
        let mut oam = vec![0u8; OAM_LEN];
        for index in 0..SPRITE_COUNT {
            oam[index * 4] = 0xF0;
            oam[HIGH_TABLE + index / 4] |= 0x01 << ((index % 4) * 2);
        }
        let line = sprites_on_line(&oam, 0, 0);
        assert_eq!(line.count, 0);
        assert!(!line.range_over);
        assert!(!line.time_over);
    }

    #[test]
    fn thirty_two_sprites_fill_a_line_and_a_thirty_third_sets_range_over() {
        // Zeroed OAM puts every sprite at X 0 and Y 0, so all 128 are on screen
        // and in range on line 0. Small sprites cost one slice each, so 32 fit
        // the time limit.
        let oam = vec![0u8; OAM_LEN];
        let line = sprites_on_line(&oam, 0, 0);
        assert_eq!(line.count, MAX_PER_LINE);
        assert_eq!(line.indices[0], 0);
        assert_eq!(line.indices[31], 31);
        assert!(line.range_over);
        assert!(!line.time_over);
    }

    #[test]
    fn off_line_sprites_do_not_count_toward_the_range_limit() {
        // Sprites 10-41 are on line 0, which is exactly 32. Every other sprite
        // is off line 0.
        let mut oam = vec![0u8; OAM_LEN];
        for index in 0..SPRITE_COUNT {
            let on_line = (10..42).contains(&index);
            oam[index * 4 + 1] = if on_line { 0 } else { 100 };
        }
        let line = sprites_on_line(&oam, 0, 0);
        assert_eq!(line.count, MAX_PER_LINE);
        assert_eq!(line.indices[0], 10);
        assert!(!line.range_over);
    }

    #[test]
    fn slice_limit_skips_leading_sprites_until_the_rest_fit() {
        // Large sprites are two slices wide: 17 of them use all 34 slices.
        let fits = sprites_on_line(&large_on_line_zero(17), 0, 0);
        assert_eq!(fits.count, 17);
        assert_eq!(fits.indices[0], 0);
        assert!(!fits.time_over);
        // 18 use 36 slices. Sprite 0 is skipped: after it, 34 slices remain,
        // which is not under 34. Sprites 1-17 are drawn.
        let over = sprites_on_line(&large_on_line_zero(18), 0, 0);
        assert_eq!(over.count, 17);
        assert_eq!(over.indices[0], 1);
        assert_eq!(over.indices[16], 17);
        assert!(over.time_over);
        assert!(!over.range_over);
    }

    #[test]
    fn part_tile_steps_across_columns_and_rows() {
        assert_eq!(part_tile(0x001, 1, 0), 0x002);
        assert_eq!(part_tile(0x001, 0, 1), 0x011);
        assert_eq!(part_tile(0x101, 1, 1), 0x112);
    }

    #[test]
    fn part_tile_wraps_inside_its_sixteen_tile_row() {
        // Column 15 plus one wraps to column 0 of the same row.
        assert_eq!(part_tile(0x00F, 1, 0), 0x000);
        // Row 15 plus one wraps to row 0 and keeps bit 8.
        assert_eq!(part_tile(0x1F0, 0, 1), 0x100);
    }

    #[test]
    fn tile_address_splits_at_tile_100() {
        assert_eq!(tile_address(0x00, 0x000), 0x0000);
        assert_eq!(tile_address(0x00, 0x001), 0x0020);
        assert_eq!(tile_address(0x00, 0x0FF), 0x1FE0);
        assert_eq!(tile_address(0x00, 0x100), 0x2000);
    }

    #[test]
    fn name_gap_moves_tiles_100_and_up() {
        // Base 1 (16 KB), gap 1 (8 KB).
        assert_eq!(tile_address(0x09, 0x0FF), 0x4000 + 0x1FE0);
        assert_eq!(tile_address(0x09, 0x100), 0x4000 + 0x2000 + 0x2000);
    }

    #[test]
    fn name_base_wraps_in_64_kb_of_vram() {
        assert_eq!(tile_address(0x04, 0x000), 0x0000);
        assert_eq!(tile_address(0x05, 0x000), 0x4000);
    }

    #[test]
    fn part_position_applies_flips_over_the_whole_sprite() {
        assert_eq!(part_position(false, false, 16, 16, 0, 0), (0, 0, 0, 0));
        // Horizontal flip: on-screen column 0 is column 15 of the pattern.
        assert_eq!(part_position(true, false, 16, 16, 0, 0), (1, 0, 7, 0));
        // Vertical flip on a 16x32 sprite: row 0 is row 31, in part 3.
        assert_eq!(part_position(false, true, 16, 32, 0, 0), (0, 3, 0, 7));
    }
}
