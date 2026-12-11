//! Offset-per-tile (milestone 8c). In modes 2 and 4, BG3's tilemap is read as
//! an offset table for BG1 and BG2: each 8-pixel column of the layer can take
//! its horizontal and vertical scroll from a BG3 entry. The entries are 8x8
//! cells, or 16x16 cells when BG3 uses 16x16 tiles (BGMODE bit 6).
//!
//! Sources: snes9x DO_BG and DrawBackgroundOffset (gfx.cpp L346-372 and
//! L1232-1458), relayed in part. Relayed and used here:
//! - The table row is BG3VOFS alone. snes9x stores BG3VOFS + 1 per line and
//!   subtracts 1 on read, so VOff is the register value. The output line is
//!   not added (relay Q1 and Q3).
//! - Column: ((BG3HOFS + Left - 1) & mask) >> 3, with mask 0x1FF for 8x8 cells
//!   and 0x3FF for 16x16 cells. For 16x16 cells the entry index is that column
//!   halved. Indices past 32 move to the second screen block.
//! - Rows: BG3VOFS >> shift for horizontal entries, and (BG3VOFS + VOffOff) >>
//!   shift for vertical entries. Shift is 3 for 8x8 cells and 4 for 16x16.
//! - Enable bits: 0x2000 << bg (BG1 bit 13, BG2 bit 14).
//! - Leftmost column: the first 8 - (hscroll & 7) pixels keep the layer's own
//!   scroll.
//!
//! Relay Q4 (answered): the table row has no output-line term. It is computed
//! per line from BG3VOFS alone, so the table row changes only when BG3VOFS
//! changes, not down the screen. This is a source result that looks unusual
//! for hardware, so it needs a frame check. No frame has been compared; mode 2
//! and mode 4 rendering is unverified.

/// Entry bit 15, mode 4 only: the entry is a vertical offset, not horizontal.
const VERTICAL_BIT: u16 = 0x8000;

/// One offset-per-tile layer's view of BG3, copied once per line.
#[derive(Clone, Copy)]
pub struct Table {
    /// BG3SC: map base in bits 7-2, map size in bits 1-0.
    pub screen: u8,
    /// BG3HOFS, 10 bits.
    pub hscroll: u16,
    /// BG3VOFS, 10 bits. It also selects the table row.
    pub vscroll: u16,
    /// Entry bit that enables offsets for this layer: 0x2000 for BG1, 0x4000 for BG2.
    pub enable: u16,
    /// Added to vscroll before the vertical row: 8 in mode 2 (DO_BG voffoff), 0 in mode 4.
    pub row_delta: usize,
    /// Mode 4: bit 15 of an entry marks it as a vertical offset.
    pub vertical_in_entry: bool,
    /// BG3 uses 16x16 tiles (BGMODE bit 6): 16-pixel offset cells.
    pub big: bool,
}

impl Table {
    /// Horizontal and vertical scroll for screen column x. Where no offset
    /// applies, the layer's own base_h and base_v are returned.
    pub fn scroll_for(&self, vram: &[u8], x: usize, base_h: u16, base_v: u16) -> (u16, u16) {
        let fine = base_h & 7;
        // The leftmost part of the line, up to the layer's first tile boundary,
        // is never offset (snes9x gfx.cpp L1314-1327).
        let first = usize::from(8 - fine);
        if x < first {
            return (base_h, base_v);
        }
        // Start of the 8-pixel column that holds x (snes9x Left).
        let left = first + (x - first) / 8 * 8;
        // 8x8 cells: 512-pixel offset space. 16x16 cells: 1024 pixels.
        let (width_mask, cell_bits): (usize, u32) =
            if self.big { (0x03FF, 4) } else { (0x01FF, 3) };
        // snes9x HOffTile, with the column halved for 16x16 cells.
        let column = (usize::from(self.hscroll) + left - 1) & width_mask;
        let cell_x = column >> cell_bits;
        let scroll = usize::from(self.vscroll);
        let entry_h = entry(vram, self.screen, cell_x, scroll >> cell_bits);
        let (h_cell, v_cell) = if self.vertical_in_entry {
            if (entry_h & VERTICAL_BIT) != 0 {
                (0, entry_h)
            } else {
                (entry_h, 0)
            }
        } else {
            let v_row = (scroll + self.row_delta) >> cell_bits;
            (entry_h, entry(vram, self.screen, cell_x, v_row))
        };
        let mut h = base_h;
        let mut v = base_v;
        if (h_cell & self.enable) != 0 {
            // Bits 3-9 replace the coarse scroll; the layer keeps its fine scroll.
            h = (h_cell & 0x03F8) | fine;
        }
        if (v_cell & self.enable) != 0 {
            v = v_cell & 0x03FF;
        }
        (h, v)
    }
}

/// BG3 tilemap entry at a cell. The map repeats across its size, as snes9x's
/// screen-block pointers do for a 32-wide or 32-high map.
fn entry(vram: &[u8], screen: u8, cell_x: usize, cell_y: usize) -> u16 {
    let maps_x = if (screen & 0x01) != 0 { 2 } else { 1 };
    let maps_y = if (screen & 0x02) != 0 { 2 } else { 1 };
    let cx = cell_x % (maps_x * 32);
    let cy = cell_y % (maps_y * 32);
    let base = (usize::from(screen & 0xFC) << 9) + ((cy / 32) * maps_x + cx / 32) * 0x800;
    word(vram, base + (cy % 32) * 64 + (cx % 32) * 2)
}

/// Little-endian VRAM word at a byte address, wrapping at 64 KB.
fn word(vram: &[u8], addr: usize) -> u16 {
    let low = u16::from(vram[addr & 0xFFFF]);
    let high = u16::from(vram[(addr + 1) & 0xFFFF]);
    low | (high << 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppu::render::FB_WIDTH;
    use crate::ppu::{Ppu, CGADD, CGDATA, INIDISP};

    fn blank() -> Vec<u8> {
        vec![0u8; 0x10000]
    }

    fn put(vram: &mut [u8], addr: usize, value: u16) {
        let [low, high] = value.to_le_bytes();
        vram[addr] = low;
        vram[addr + 1] = high;
    }

    /// Mode 2 table: BG3 map at $0000, BG1 enable bit, row delta 8, 8x8 cells.
    fn table_mode2() -> Table {
        Table {
            screen: 0x00,
            hscroll: 0,
            vscroll: 0,
            enable: 0x2000,
            row_delta: 8,
            vertical_in_entry: false,
            big: false,
        }
    }

    #[test]
    fn leftmost_column_keeps_the_layer_scroll() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let t = table_mode2();
        assert_eq!(t.scroll_for(&vram, 0, 0, 0), (0, 0));
        assert_eq!(t.scroll_for(&vram, 7, 0, 0), (0, 0));
        // Fine scroll 3: the leftmost part is x 0-4. From x 5 the entry
        // applies and the fine scroll stays in the low bits.
        assert_eq!(t.scroll_for(&vram, 4, 3, 0), (3, 0));
        assert_eq!(t.scroll_for(&vram, 5, 3, 0), (0x13, 0));
    }

    #[test]
    fn one_entry_covers_one_eight_pixel_column() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let t = table_mode2();
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 15, 0, 0), (0x10, 0));
        // Column 1 is table entry 1, which is empty.
        assert_eq!(t.scroll_for(&vram, 16, 0, 0), (0, 0));
    }

    #[test]
    fn enable_bit_selects_the_layer() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let bg2 = Table {
            enable: 0x4000,
            ..table_mode2()
        };
        assert_eq!(bg2.scroll_for(&vram, 8, 0, 0), (0, 0));
        put(&mut vram, 0, 0x4010);
        assert_eq!(bg2.scroll_for(&vram, 8, 0, 0), (0x10, 0));
        assert_eq!(table_mode2().scroll_for(&vram, 8, 0, 0), (0, 0));
    }

    #[test]
    fn bg3_horizontal_scroll_moves_the_column_read() {
        let mut vram = blank();
        put(&mut vram, 2, 0x2010); // table column 1, row 0
        let t = Table {
            hscroll: 8,
            ..table_mode2()
        };
        // The slice at x = 8 reads table column (8 + 8 - 1) >> 3 = 1.
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 16, 0, 0), (0, 0));
    }

    #[test]
    fn mode2_vertical_offset_comes_from_the_row_below() {
        let mut vram = blank();
        put(&mut vram, 64, 0x2005); // row 1, column 0: vertical entry
                                    // The vertical row is (BG3VOFS + 8) >> 3. With BG3VOFS 0 or 7 it is
                                    // row 1. There is no output-line argument: the row ignores the line.
        assert_eq!(table_mode2().scroll_for(&vram, 8, 0, 0), (0, 5));
        let t7 = Table {
            vscroll: 7,
            ..table_mode2()
        };
        assert_eq!(t7.scroll_for(&vram, 8, 0, 0), (0, 5));
    }

    #[test]
    fn horizontal_row_follows_bg3_vscroll() {
        let mut vram = blank();
        put(&mut vram, 64, 0x2020); // row 1, column 0
                                    // The horizontal row is BG3VOFS >> 3: BG3VOFS 0 reads row 0 (empty),
                                    // BG3VOFS 8 reads row 1.
        assert_eq!(table_mode2().scroll_for(&vram, 8, 0, 0).0, 0);
        let t8 = Table {
            vscroll: 8,
            ..table_mode2()
        };
        assert_eq!(t8.scroll_for(&vram, 8, 0, 0).0, 0x20);
    }

    #[test]
    fn mode4_bit_15_makes_the_entry_vertical() {
        let mut vram = blank();
        put(&mut vram, 0, 0xA007); // bits 15 and 13, value 7: vertical offset
        let t = Table {
            row_delta: 0,
            vertical_in_entry: true,
            ..table_mode2()
        };
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0, 7));
        // Without bit 15 the same entry is a horizontal offset.
        put(&mut vram, 0, 0x2010);
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0x10, 0));
    }

    #[test]
    fn big_cells_use_one_entry_per_sixteen_pixels() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010); // cell 0
        put(&mut vram, 2, 0x2020); // cell 1
                                   // vscroll 8: horizontal row 0, vertical row 1 (empty).
        let t = Table {
            big: true,
            vscroll: 8,
            ..table_mode2()
        };
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 16, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 24, 0, 0), (0x20, 0));
    }

    #[test]
    fn big_vertical_row_changes_at_bg3vofs_8() {
        let mut vram = blank();
        put(&mut vram, 64, 0x2005); // row 1, column 0
                                    // 16-line rows: the vertical row is (BG3VOFS + 8) >> 4.
        let t8 = Table {
            big: true,
            vscroll: 8,
            ..table_mode2()
        };
        assert_eq!(t8.scroll_for(&vram, 8, 0, 0), (0, 5));
        let t7 = Table {
            big: true,
            vscroll: 7,
            ..table_mode2()
        };
        assert_eq!(t7.scroll_for(&vram, 8, 0, 0), (0, 0));
    }

    #[test]
    fn big_table_wraps_at_1024_pixels() {
        let mut vram = blank();
        // Screen 0x01: 64 cells wide. Cell 32 starts the second block at $0800.
        put(&mut vram, 0x800, 0x2040);
        let t = Table {
            screen: 0x01,
            hscroll: 512,
            vscroll: 8,
            big: true,
            ..table_mode2()
        };
        // 16x16 cells: (512 + 7) & 0x3FF = 519, cell 32.
        assert_eq!(t.scroll_for(&vram, 8, 0, 0), (0x40, 0));
        // 8x8 cells: (512 + 7) & 0x1FF = 7, cell 0 (empty).
        let small = Table { big: false, ..t };
        assert_eq!(small.scroll_for(&vram, 8, 0, 0), (0, 0));
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let fb = p.framebuffer();
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(fb[i]) | (u16::from(fb[i + 1]) << 8)
    }

    /// Mode 2, BG1 with 4bpp tile 1 (solid index 1) at map column 1 of row 0.
    /// Backdrop 0x7C00, colour 1 is 0x03E0.
    fn mode2_scene() -> Ppu {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(0x2105, 0x02); // BGMODE: mode 2
        p.write(0x210B, 0x01); // BG12NBA: BG1 characters at $2000
        p.write(0x2109, 0x08); // BG3SC: BG3 map at $1000
        p.write(0x212C, 0x01); // TM: BG1 on the main screen
        p.write(CGADD, 0);
        p.write(CGDATA, 0x00);
        p.write(CGDATA, 0x7C); // CGRAM 0 = 0x7C00
        p.write(CGADD, 1);
        p.write(CGDATA, 0xE0);
        p.write(CGDATA, 0x03); // CGRAM 1 = 0x03E0
        for fy in 0..8 {
            // Tile 1 at $2020 (4bpp, 32 bytes): plane 0 set on every row.
            p.vram.bytes_mut()[0x2020 + fy * 2] = 0xFF;
        }
        p.vram.bytes_mut()[2] = 0x01; // BG1 map row 0, column 1: tile 1
        p
    }

    #[test]
    fn mode2_offset_moves_bg1_columns_in_the_render() {
        let mut p = mode2_scene();
        p.render_line(0);
        assert_eq!(pixel(&p, 8, 0), 0x03E0);
        // BG3 table entry for column 0, row 0: BG1 enable bit, offset 8.
        p.vram.bytes_mut()[0x1000] = 0x08;
        p.vram.bytes_mut()[0x1001] = 0x20;
        p.render_line(0);
        // The slice at x = 8 now reads BG1 pixel 16, column 2, which is empty.
        assert_eq!(pixel(&p, 8, 0), 0x7C00);
    }
}
