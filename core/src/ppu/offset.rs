//! Offset-per-tile (milestone 8c). In modes 2, 4 and 6, BG3's tilemap is read
//! as an offset table for BG1 and BG2: each 8-pixel column of the layer can
//! take its horizontal and vertical scroll from a BG3 entry.
//!
//! Sources: snes9x DO_BG (gfx.cpp L346-372) and DrawBackgroundOffset (gfx.cpp
//! L1232-1458), relayed in part. Confirmed by the relay: the DO_BG parameter
//! meanings, BG3 as the table, the enable bits (0x2000 << bg), the leftmost
//! column rule, the horizontal and vertical application, and the 8x8 column
//! wrap.
//!
//! ASSUMPTION: the BG3 row is taken from (output line + BG3VOFS), so the table
//! row for line y is one line behind BG3's own display line. The relay summary
//! shows VOff without the line term. Confirm the exact expression by relay.
//!
//! NOT IMPLEMENTED: BG3 16x16 offset cells. Layers with BG3 16x16 use the 8x8
//! path until the 16x16 lookup is relayed.

/// Entry bit 15, mode 4 only: the entry is a vertical offset, not horizontal.
const VERTICAL_BIT: u16 = 0x8000;

/// One offset-per-tile layer's view of BG3, copied once per line.
#[derive(Clone, Copy)]
pub struct Table {
    /// BG3SC: map base in bits 7-2, map size in bits 1-0.
    pub screen: u8,
    /// BG3HOFS and BG3VOFS, 10 bits each.
    pub hscroll: u16,
    pub vscroll: u16,
    /// Entry bit that enables offsets for this layer: 0x2000 for BG1, 0x4000 for BG2.
    pub enable: u16,
    /// Rows below the horizontal lookup for the vertical one: 8 in mode 2
    /// (DO_BG voffoff), 0 in mode 4.
    pub row_delta: usize,
    /// Mode 4: one entry gives either a horizontal offset or, with bit 15 set,
    /// a vertical one.
    pub vertical_in_entry: bool,
}

impl Table {
    /// Horizontal and vertical scroll for screen pixel (x, y). Where no offset
    /// applies, the layer's own `base_h` and `base_v` are returned.
    pub fn scroll_for(
        &self,
        vram: &[u8],
        x: usize,
        y: usize,
        base_h: u16,
        base_v: u16,
    ) -> (u16, u16) {
        let fine = base_h & 7;
        // The leftmost column, up to the layer's first tile boundary, is never
        // offset (snes9x gfx.cpp L1314-1327).
        let first = usize::from(8 - fine);
        if x < first {
            return (base_h, base_v);
        }
        // Start of the 8-pixel column that holds x (snes9x Left).
        let left = first + (x - first) / 8 * 8;
        // Table column: snes9x HOffTile = ((HOff + Left - 1) & 0x1FF) >> 3 for 8x8 cells.
        let col = ((usize::from(self.hscroll) + left - 1) & 0x1FF) >> 3;
        // Table row for this line (ASSUMPTION, see the module note).
        let line = y + usize::from(self.vscroll);
        let entry_h = entry(vram, self.screen, col, line >> 3);
        let (h_cell, v_cell) = if self.vertical_in_entry {
            if (entry_h & VERTICAL_BIT) != 0 {
                (0, entry_h)
            } else {
                (entry_h, 0)
            }
        } else {
            (
                entry_h,
                entry(vram, self.screen, col, (line + self.row_delta) >> 3),
            )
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

    /// Mode 2 table: BG3 map at $0000, BG1 enable bit, row delta 8.
    fn table_mode2() -> Table {
        Table {
            screen: 0x00,
            hscroll: 0,
            vscroll: 0,
            enable: 0x2000,
            row_delta: 8,
            vertical_in_entry: false,
        }
    }

    #[test]
    fn leftmost_column_keeps_the_layer_scroll() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let t = table_mode2();
        assert_eq!(t.scroll_for(&vram, 0, 0, 0, 0), (0, 0));
        assert_eq!(t.scroll_for(&vram, 7, 0, 0, 0), (0, 0));
        // Fine scroll 3: the leftmost column is x 0-4. From x 5 the entry
        // applies and the fine scroll stays in the low bits.
        assert_eq!(t.scroll_for(&vram, 4, 0, 3, 0), (3, 0));
        assert_eq!(t.scroll_for(&vram, 5, 0, 3, 0), (0x13, 0));
    }

    #[test]
    fn one_entry_covers_one_eight_pixel_column() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let t = table_mode2();
        assert_eq!(t.scroll_for(&vram, 8, 0, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 15, 0, 0, 0), (0x10, 0));
        // Column 1 is table entry 1, which is empty.
        assert_eq!(t.scroll_for(&vram, 16, 0, 0, 0), (0, 0));
    }

    #[test]
    fn enable_bit_selects_the_layer() {
        let mut vram = blank();
        put(&mut vram, 0, 0x2010);
        let bg2 = Table {
            enable: 0x4000,
            ..table_mode2()
        };
        assert_eq!(bg2.scroll_for(&vram, 8, 0, 0, 0), (0, 0));
        put(&mut vram, 0, 0x4010);
        assert_eq!(bg2.scroll_for(&vram, 8, 0, 0, 0), (0x10, 0));
        assert_eq!(table_mode2().scroll_for(&vram, 8, 0, 0, 0), (0, 0));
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
        assert_eq!(t.scroll_for(&vram, 8, 0, 0, 0), (0x10, 0));
        assert_eq!(t.scroll_for(&vram, 16, 0, 0, 0), (0, 0));
    }

    #[test]
    fn mode2_vertical_offset_comes_from_the_row_below() {
        let mut vram = blank();
        put(&mut vram, 64, 0x2005); // row 1, column 0: vertical entry
        let t = table_mode2();
        // Vertical row is (y + 8) >> 3: row 1 for y 0 and y 7, row 2 for y 8.
        assert_eq!(t.scroll_for(&vram, 8, 0, 0, 0), (0, 5));
        assert_eq!(t.scroll_for(&vram, 8, 7, 0, 0), (0, 5));
        assert_eq!(t.scroll_for(&vram, 8, 8, 0, 0), (0, 0));
    }

    #[test]
    fn horizontal_row_follows_the_output_line() {
        let mut vram = blank();
        put(&mut vram, 64, 0x2020); // row 1, column 0
        let t = table_mode2();
        // Horizontal row is y >> 3: line 7 reads row 0 (empty), line 8 reads row 1.
        assert_eq!(t.scroll_for(&vram, 8, 7, 0, 0).0, 0);
        assert_eq!(t.scroll_for(&vram, 8, 8, 0, 0).0, 0x20);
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
        assert_eq!(t.scroll_for(&vram, 8, 0, 0, 0), (0, 7));
        // Without bit 15 the same entry is a horizontal offset.
        put(&mut vram, 0, 0x2010);
        assert_eq!(t.scroll_for(&vram, 8, 0, 0, 0), (0x10, 0));
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let fb = p.framebuffer();
        let i = (y * FB_WIDTH + x) * 2;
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
