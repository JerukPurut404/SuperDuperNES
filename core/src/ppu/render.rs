//! Background and sprite rendering, and the framebuffer (milestones 7c, 7e, 7f).
//!
//! Scope: BG modes 0-6 and the mode 7 plane. Layers are 2bpp, 4bpp or 8bpp,
//! 8x8 or 16x16 tiles (hi-res forces 8 pixels wide), with per-tile flips and
//! priority. Also: the BG3-on-top bit (mode 1), INIDISP brightness, forced
//! blank, the TM and TS layer enables, direct colour (CGWSEL bit 0), colour
//! math (see `colour.rs`) limited to the math window, and sprites. Modes 2, 4
//! and 6 use offset-per-tile (see `offset.rs`). Modes 5 and 6 are hi-res: each
//! logical pixel fills two output columns (see `render_line`). Mosaic and
//! interlace are not modelled.
//!
//! A line is drawn when its scanline-start event fires, from register and VRAM
//! state at that moment, so writes made partway through a line show on the next
//! line. ASSUMPTION: hardware latches some registers partway into the line.
//!
//! The layout facts this file relies on (tilemap entry bits, BGnSC and BGnNBA
//! units, BGMODE bit positions, 4bpp plane order, mode 1 priority order, sprite
//! palette base) are from memory or a single source. Each is listed as
//! ASSUMPTION in RUST-NOTES.md until checked against a second source.
use super::*;

const BGMODE: u16 = 0x2105;
const BG1SC: u16 = 0x2107;
const BG2SC: u16 = 0x2108;
const BG3SC: u16 = 0x2109;
const BG4SC: u16 = 0x210A;
const BG12NBA: u16 = 0x210B;
const BG34NBA: u16 = 0x210C;
const OBSEL: u16 = 0x2101;
const M7SEL: u16 = 0x211A;

/// TM bits 0-2 enable BG1-BG3 on the main screen; bit 4 enables sprites.
const MAIN_SCREEN_ENABLE: u16 = 0x212C;
/// TS bits 0-2 enable BG1-BG3 on the subscreen, used by colour math; bit 4
/// enables sprites there.
const SUB_SCREEN_ENABLE: u16 = 0x212D;
/// Sprite layer bit in TM and TS.
const OBJ_LAYER: u8 = 0x10;

/// BGMODE bit 3 puts BG3 in front in mode 1. ASSUMPTION.
const BGMODE_BG3_TOP: u8 = 0x08;
/// BGMODE bits 4-7 select 16x16 tiles for BG1-BG4. ASSUMPTION.
const BGMODE_BG1_BIG: u8 = 0x10;
const BGMODE_BG2_BIG: u8 = 0x20;
const BGMODE_BG3_BIG: u8 = 0x40;
const BGMODE_BG4_BIG: u8 = 0x80;

/// Tilemap entry: bits 9-0 tile, 12-10 palette, 13 priority, 14 horizontal
/// flip, 15 vertical flip. ASSUMPTION.
const ENTRY_PRIORITY: u16 = 0x2000;
const ENTRY_HFLIP: u16 = 0x4000;
const ENTRY_VFLIP: u16 = 0x8000;

pub const LINE_WIDTH: usize = 256;
/// Output columns. Each line pixel fills two of them in modes 0-4 and 7.
pub const FB_WIDTH: usize = 512;
pub const FB_HEIGHT: usize = 224;
pub const FB_BYTES: usize = FB_WIDTH * FB_HEIGHT * 2;

/// One step of the front-to-back order: a background layer at one priority
/// bit, or sprites at one OAM priority (0-3).
#[derive(Clone, Copy)]
enum Step {
    Bg(usize, bool),
    Obj(u8),
}

/// Mode 1 front-to-back order with BG3 behind. From the regs.txt chart.
/// ASSUMPTION: one source.
const ORDER_NORMAL: [Step; 10] = [
    Step::Obj(3),
    Step::Bg(0, true),
    Step::Bg(1, true),
    Step::Obj(2),
    Step::Bg(0, false),
    Step::Bg(1, false),
    Step::Obj(1),
    Step::Bg(2, true),
    Step::Obj(0),
    Step::Bg(2, false),
];

/// The same chart with BG3 in front (BGMODE bit 3). ASSUMPTION: one source.
const ORDER_BG3_TOP: [Step; 10] = [
    Step::Bg(2, true),
    Step::Obj(3),
    Step::Bg(0, true),
    Step::Bg(1, true),
    Step::Obj(2),
    Step::Bg(0, false),
    Step::Bg(1, false),
    Step::Obj(1),
    Step::Obj(0),
    Step::Bg(2, false),
];

/// Mode 0 front to back. The four 2bpp BGs sit at depths D+15/11 (BG1),
/// D+14/10 (BG2), D+7/3 (BG3) and D+6/2 (BG4), with D = 32 (gfx.cpp DO_BG).
/// OBJ at D+4+4p. ASSUMPTION: the mapping from these depths to Step is derived,
/// not confirmed by a second source.
const ORDER_MODE0: [Step; 12] = [
    Step::Obj(3),
    Step::Bg(0, true),
    Step::Bg(1, true),
    Step::Obj(2),
    Step::Bg(0, false),
    Step::Bg(1, false),
    Step::Obj(1),
    Step::Bg(2, true),
    Step::Bg(3, true),
    Step::Obj(0),
    Step::Bg(2, false),
    Step::Bg(3, false),
];

/// Modes 3, 4, 5 and 6 front to back. BG1 at D+15/7 and BG2 at D+11/3 (gfx.cpp
/// DO_BG, modes 2-5). With D = 32: OBJ3 48, BG1 hi 47, OBJ2 44, BG2 hi 43, OBJ1
/// 40, BG1 lo 39, OBJ0 36, BG2 lo 35. ASSUMPTION: derived from DO_BG, one source.
const ORDER_MODE34: [Step; 8] = [
    Step::Obj(3),
    Step::Bg(0, true),
    Step::Obj(2),
    Step::Bg(1, true),
    Step::Obj(1),
    Step::Bg(0, false),
    Step::Obj(0),
    Step::Bg(1, false),
];

/// Mode 7 front to back. The plane is depth D+7 (tileimpl.h L513-522,
/// gfx.cpp L413-418); sprites are D+4+4p (gfx.cpp L785). With D = 32 the
/// plane sits between OBJ 1 (40) and OBJ 0 (36).
const ORDER_MODE7: [Step; 5] = [
    Step::Obj(3),
    Step::Obj(2),
    Step::Obj(1),
    Step::Bg(0, false),
    Step::Obj(0),
];

/// Output row to BG line offset. snes9x stores VOffset + 1 for every BG
/// line (gfx.cpp L271-296), and its output row C is hardware scanline C + 1.
/// Spec correction, backed by that source and by the Super Bomberman 2
/// letterbox geometry. OBJ does not use it: sprite rows start at the raw Y.
const BG_LINE_OFFSET: usize = 1;

/// Per-layer setup, copied from the registers once per line.
#[derive(Clone, Copy)]
struct Layer {
    /// Colour depth: 2, 4 or 8 bits per pixel.
    bpp: u8,
    /// BGnSC. Bits 7-2: tilemap base in 2 KB steps. Bits 1-0: map size.
    screen: u8,
    /// Character data base, in bytes.
    char_base: usize,
    /// False for 8x8 tiles, true for 16x16 (height only in hi-res).
    big_tiles: bool,
    /// Hi-res (modes 5 and 6): tiles are 8 pixels wide whatever BGMODE says.
    hires: bool,
    hscroll: u16,
    vscroll: u16,
    /// First CGRAM index of this layer's colour block (mode 0 gives each BG one).
    cgram_base: u8,
    /// 8bpp layer drawn as direct colour (CGWSEL bit 0).
    direct: bool,
    /// Offset-per-tile source (modes 2, 4 and 6): BG3 supplies the scroll.
    offset: Option<offset::Table>,
}

impl Layer {
    /// Pixel at screen column `x` with the layer's own scroll.
    fn sample(&self, vram: &[u8], x: usize, y: usize) -> Option<(Colour, bool)> {
        self.sample_with(vram, x, y, self.hscroll, self.vscroll)
    }

    /// Pixel with offset-per-tile applied. On an offset layer, the scroll for
    /// this column comes from the BG3 table (offset.rs).
    fn sample_offset(&self, vram: &[u8], x: usize, y: usize) -> Option<(Colour, bool)> {
        match &self.offset {
            None => self.sample(vram, x, y),
            Some(table) => {
                let (h, v) = table.scroll_for(vram, x, self.hscroll, self.vscroll);
                self.sample_with(vram, x, y, h, v)
            }
        }
    }

    /// Tile width and height in pixels. Hi-res forces an 8-pixel width (snes9x
    /// DO_BG, `hires` sets TileSizeH to 8); the height follows BGMODE.
    fn tile_dims(&self) -> (usize, usize) {
        let side = if self.big_tiles { 16 } else { 8 };
        (if self.hires { 8 } else { side }, side)
    }

    /// Colour index (palette already applied) and tile priority, or None when
    /// the pixel is transparent. `hscroll` and `vscroll` are this pixel's scroll.
    fn sample_with(
        &self,
        vram: &[u8],
        x: usize,
        y: usize,
        hscroll: u16,
        vscroll: u16,
    ) -> Option<(Colour, bool)> {
        let (tile_w, tile_h) = self.tile_dims();
        // Bit 0 of the size makes the map 64 tiles wide; bit 1 makes it 64
        // tall. ASSUMPTION.
        let maps_x = if (self.screen & 0x01) != 0 { 2 } else { 1 };
        let maps_y = if (self.screen & 0x02) != 0 { 2 } else { 1 };
        let px = (x + usize::from(hscroll)) % (maps_x * 32 * tile_w);
        let py = (y + BG_LINE_OFFSET + usize::from(vscroll)) % (maps_y * 32 * tile_h);
        let tile_x = px / tile_w;
        let tile_y = py / tile_h;
        // Each 32x32 screen is 0x800 bytes. The screen to the right follows at
        // +0x800, the screen below at +0x1000.
        let map_base =
            (usize::from(self.screen & 0xFC) << 9) + ((tile_y / 32) * maps_x + tile_x / 32) * 0x800;
        let entry = vram_word(vram, map_base + (tile_y % 32) * 64 + (tile_x % 32) * 2);
        let mut fx = px % tile_w;
        let mut fy = py % tile_h;
        if (entry & ENTRY_HFLIP) != 0 {
            fx = tile_w - 1 - fx;
        }
        if (entry & ENTRY_VFLIP) != 0 {
            fy = tile_h - 1 - fy;
        }
        // A 16-pixel side is four 8x8 tiles: +1 to the right, +16 below. For
        // 8x8 tiles fx / 8 and fy / 8 are 0 and this changes nothing.
        let tile = (usize::from(entry & 0x03FF) + (fy / 8) * 16 + fx / 8) & 0x03FF;
        fx %= 8;
        fy %= 8;
        let index = match self.bpp {
            2 => sample_2bpp(vram, self.char_base, tile, fx, fy),
            4 => sample_4bpp(vram, self.char_base, tile, fx, fy),
            _ => sample_8bpp(vram, self.char_base, tile, fx, fy),
        };
        if index == 0 {
            return None;
        }
        let palette = ((entry >> 10) & 0x07) as u8;
        let priority = (entry & ENTRY_PRIORITY) != 0;
        if self.direct {
            return Some((
                Colour::Direct(colour::direct_colour(index, palette)),
                priority,
            ));
        }
        if self.bpp == 8 {
            // 8bpp tiles ignore the tilemap palette bits (tile.cpp case 8).
            return Some((Colour::Index(self.cgram_base + index), priority));
        }
        Some((
            Colour::Index(self.cgram_base + ((palette << self.bpp) | index)),
            priority,
        ))
    }
}

/// One opaque sprite pixel: CGRAM index, OAM priority and palette.
#[derive(Clone, Copy)]
struct ObjPixel {
    index: u8,
    priority: u8,
    palette: u8,
}

/// The colour a layer supplies: a CGRAM index, or a direct colour word.
#[derive(Clone, Copy)]
enum Colour {
    Index(u8),
    Direct(u16),
}

/// Which layer supplied a pixel, for colour math.
#[derive(Clone, Copy)]
enum Source {
    Backdrop,
    Bg(usize),
    Obj(u8),
}

/// One logical pixel after layer selection, before colour math.
#[derive(Clone, Copy)]
struct Resolved {
    /// The main layer (the backdrop when none is opaque).
    source: Source,
    /// Its colour word, before the colour window's force-black.
    word: u16,
    /// The colour window clips this pixel to black before math.
    forced_black: bool,
    /// Inside the colour math window.
    in_window: bool,
    /// A subscreen layer pixel is here and CGWSEL bit 1 is set (the depth flag).
    sub_layer: bool,
    /// Subscreen colour: the layer's colour, or the backdrop when none.
    sub_word: u16,
}

impl Resolved {
    const EMPTY: Resolved = Resolved {
        source: Source::Backdrop,
        word: 0,
        forced_black: false,
        in_window: false,
        sub_layer: false,
        sub_word: 0,
    };
}

/// Line-wide colour settings, read once per line.
#[derive(Clone, Copy)]
struct MathSettings {
    cgwsel: u8,
    cgadsub: u8,
    /// COLDATA fixed colour: the subscreen operand when no layer pixel is there.
    fixed: u16,
    /// CGWSEL bit 1: subscreen layers are used for colour math.
    sub_layers: bool,
}

impl MathSettings {
    fn subtract(self) -> bool {
        (self.cgadsub & colour::SUBTRACT) != 0
    }

    /// Whether colour math applies to this pixel's main source.
    fn math_on(self, px: &Resolved) -> bool {
        colour::math_allowed(self.cgwsel, px.in_window)
            && math_enabled_for_source(self.cgadsub, px.source)
    }

    /// Output column 2N+1: main pixel N, mathed with subscreen pixel N.
    fn odd(self, px: &Resolved) -> u16 {
        let main = if px.forced_black { 0 } else { px.word };
        if !self.math_on(px) {
            return main;
        }
        let operand = if px.sub_layer {
            px.sub_word
        } else {
            self.fixed
        };
        colour::combine(
            main,
            operand,
            self.subtract(),
            colour::half_applies(self.cgadsub, self.sub_layers, px.sub_layer, px.forced_black),
        )
    }

    /// Output column 2N+2 (and column 0 for N = 0). `sub_next` is subscreen
    /// pixel N+1 and is the main operand. The depth flag, clip state and
    /// unclipped colour come from main pixel N.
    fn even(self, px: &Resolved, sub_next: u16) -> u16 {
        let sub = if px.forced_black { 0 } else { sub_next };
        if !self.math_on(px) {
            return sub;
        }
        let operand = if px.sub_layer { px.word } else { self.fixed };
        colour::combine(
            sub,
            operand,
            self.subtract(),
            colour::half_applies(self.cgadsub, self.sub_layers, px.sub_layer, px.forced_black),
        )
    }
}

/// Word at a VRAM byte address. Wraps at 64 KB.
fn vram_word(vram: &[u8], addr: usize) -> u16 {
    let low = u16::from(vram[addr & 0xFFFF]);
    let high = u16::from(vram[(addr + 1) & 0xFFFF]);
    low | (high << 8)
}

/// One pixel's colour bits from a row word. Plane 0 is the low byte, plane 1
/// the high byte. Pixel 0 is the leftmost, at bit 7.
fn plane_pair(word: u16, fx: usize) -> u8 {
    let low = (word >> (7 - fx)) & 1;
    let high = (word >> (15 - fx)) & 1;
    (low | (high << 1)) as u8
}

/// 2bpp tile: one word per row, 16 bytes per tile.
fn sample_2bpp(vram: &[u8], base: usize, tile: usize, fx: usize, fy: usize) -> u8 {
    plane_pair(vram_word(vram, base + tile * 16 + fy * 2), fx)
}

/// 4bpp tile: planes 0-1 in the first 16 bytes, planes 2-3 in the next 16.
fn sample_4bpp(vram: &[u8], base: usize, tile: usize, fx: usize, fy: usize) -> u8 {
    let row = base + tile * 32 + fy * 2;
    plane_pair(vram_word(vram, row), fx) | (plane_pair(vram_word(vram, row + 16), fx) << 2)
}

/// 8bpp tile: 64 bytes. Planes 0-1 in the first 16 bytes, planes 2-3 at +16,
/// planes 4-5 at +32 and planes 6-7 at +48. Confirmed by snes9x ConvertTile8 (tile.cpp L82-95).
fn sample_8bpp(vram: &[u8], base: usize, tile: usize, fx: usize, fy: usize) -> u8 {
    let row = base + tile * 64 + fy * 2;
    plane_pair(vram_word(vram, row), fx)
        | (plane_pair(vram_word(vram, row + 16), fx) << 2)
        | (plane_pair(vram_word(vram, row + 32), fx) << 4)
        | (plane_pair(vram_word(vram, row + 48), fx) << 6)
}

/// BGnNBA nibble to a character base in bytes, in 8 KB units. ASSUMPTION.
fn nibble_base(nibble: u8) -> usize {
    usize::from(nibble) << 13
}

/// The BGR555 word for a layer's colour: a CGRAM entry, or a direct colour word.
fn colour_word(cgram: &Cgram, source_colour: Colour) -> u16 {
    match source_colour {
        Colour::Index(index) => cgram_word(cgram, index),
        Colour::Direct(word) => word,
    }
}

fn cgram_word(cgram: &Cgram, index: u8) -> u16 {
    u16::from(cgram.byte(index, false)) | (u16::from(cgram.byte(index, true)) << 8)
}

/// Scales a BGR555 colour by brightness (0-15). Each channel is rounded to
/// nearest: round(v * level / 15), computed as (v * level + 7) / 15. This
/// matches snes9x mul_brightness rows 1 and 8 (globals.cpp L90-91, L104-105);
/// the other rows are not relayed.
fn scaled(colour: u16, brightness: u8) -> u16 {
    let level = u16::from(brightness);
    let channel = |shift: u16| (((colour >> shift) & 0x1F) * level + 7) / 15;
    channel(0) | (channel(5) << 5) | (channel(10) << 10)
}

/// Mode 7: the plane is the only BG layer, so its pixel stands in for layer 0
/// at priority clear, and layers 1 and 2 are removed. With direct colour on
/// (CGWSEL bit 0), the plane index is a direct colour with palette 0.
fn mode7_override(
    raw: [Option<(Colour, bool)>; 4],
    plane: Option<&[Option<u8>; LINE_WIDTH]>,
    x: usize,
    direct: bool,
) -> [Option<(Colour, bool)>; 4] {
    match plane {
        None => raw,
        Some(row) => {
            let plane_colour = |index: u8| {
                if direct {
                    Colour::Direct(colour::direct_colour(index, 0))
                } else {
                    Colour::Index(index)
                }
            };
            [
                row[x].map(|index| (plane_colour(index), false)),
                None,
                None,
                None,
            ]
        }
    }
}

/// Writes one output column (little-endian BGR555).
fn put_pixel(fb: &mut [u8], x: usize, word: u16) {
    let [low, high] = word.to_le_bytes();
    fb[x * 2] = low;
    fb[x * 2 + 1] = high;
}

/// The front-most opaque pixel among the layers enabled in `mask`, as
/// (source, colour). `order` runs front to back. `obj` is the winning
/// sprite pixel of this column, if any.
fn front_pixel(
    raw: &[Option<(Colour, bool)>; 4],
    obj: Option<ObjPixel>,
    order: &[Step],
    mask: u8,
) -> Option<(Source, Colour)> {
    order.iter().find_map(|&step| match step {
        Step::Bg(layer, high) => {
            if ((mask >> layer) & 1) == 0 {
                return None;
            }
            match raw[layer] {
                Some((index, priority)) if priority == high => Some((Source::Bg(layer), index)),
                _ => None,
            }
        }
        Step::Obj(priority) => {
            if (mask & OBJ_LAYER) == 0 {
                return None;
            }
            obj.filter(|pixel| pixel.priority == priority)
                .map(|pixel| (Source::Obj(pixel.palette), Colour::Index(pixel.index)))
        }
    })
}

/// Colour math for one source. Sprites take part only with palettes 4-7 and
/// CGADSUB bit 4 set. The excerpt's note on palettes 4-7 is a single source.
/// ASSUMPTION.
fn math_enabled_for_source(cgadsub: u8, source: Source) -> bool {
    match source {
        Source::Backdrop => colour::math_enabled_for(cgadsub, None),
        Source::Bg(layer) => colour::math_enabled_for(cgadsub, Some(layer)),
        Source::Obj(palette) => palette >= 4 && colour::math_enabled_for(cgadsub, Some(4)),
    }
}

/// Sprite pixels for one line. The lowest OAM index with an opaque pixel wins
/// each column. `listed` holds the sprites the line limits kept, in OAM order.
/// ASSUMPTION for the overlap rule.
fn obj_line_pixels(
    oam: &[u8],
    vram: &[u8],
    obsel: u8,
    line: usize,
    listed: &sprites::LineSprites,
) -> [Option<ObjPixel>; LINE_WIDTH] {
    let mut out = [None; LINE_WIDTH];
    let select = sprites::size_select(obsel);
    for &entry in &listed.indices[..listed.count] {
        let sprite = sprites::decode(oam, usize::from(entry));
        let (width, height) = sprites::size_of(select, sprite.large);
        // The line limit kept this sprite, so the row is inside its height.
        let row = (line + 256 - usize::from(sprite.y)) % 256;
        for col in 0..width {
            let Ok(x) = usize::try_from(i32::from(sprite.x) + col as i32) else {
                continue;
            };
            if x >= LINE_WIDTH || out[x].is_some() {
                continue;
            }
            let (part_x, part_y, fx, fy) =
                sprites::part_position(sprite.hflip, sprite.vflip, width, height, col, row);
            let tile = sprites::part_tile(sprite.tile, part_x, part_y);
            // Each 8x8 part is one 4bpp tile at its own address.
            let index = sample_4bpp(vram, sprites::tile_address(obsel, tile), 0, fx, fy);
            if index == 0 {
                continue;
            }
            out[x] = Some(ObjPixel {
                index: 0x80 | (sprite.palette << 4) | index,
                priority: sprite.priority,
                palette: sprite.palette,
            });
        }
    }
    out
}

impl Ppu {
    /// The framebuffer: FB_WIDTH x FB_HEIGHT output columns, one little-endian
    /// BGR555 word each. Not part of the save state.
    pub fn framebuffer(&self) -> &[u8] {
        &self.fb
    }

    /// Frame event: true at V-blank start, false at line 0.
    pub fn set_in_vblank(&mut self, on: bool) {
        self.in_vblank = on;
        if !on {
            // V-blank has ended. Start this frame's overflow flags afresh.
            self.range_over = false;
            self.time_over = false;
        }
    }

    /// Draws one visible line into its framebuffer row. Modes 0-4 and 7 fill
    /// both output columns of each logical pixel N with the same value.
    /// Modes 5 and 6 pair the columns as relayed from snes9x
    /// (tileimpl-h2x1.cpp L15-21): column 2N+1 is main pixel N mathed with
    /// subscreen pixel N; column 2N+2 is subscreen pixel N+1 mathed with main
    /// pixel N; column 0 is subscreen pixel 0 mathed with main pixel 0; column
    /// 511 is main pixel 255 alone. ASSUMPTION until checked: relay Q9
    /// (subscreen storage in the sub pass) is pending.
    pub fn render_line(&mut self, line: usize) {
        debug_assert!(line < FB_HEIGHT, "line {line} is off screen");
        let inidisp = self.reg(INIDISP);
        let bgmode = self.reg(BGMODE);
        let brightness = inidisp & 0x0F;
        let main_mask = self.reg(MAIN_SCREEN_ENABLE);
        let sub_mask = self.reg(SUB_SCREEN_ENABLE);
        let obsel = self.reg(OBSEL);
        let cgwsel = self.reg(colour::CGWSEL);
        let cgadsub = self.reg(colour::CGADSUB);
        let window = [
            self.reg(colour::WH0),
            self.reg(colour::WH1),
            self.reg(colour::WH2),
            self.reg(colour::WH3),
        ];
        let wobjsel = self.reg(colour::WOBJSEL);
        let wobjlog = self.reg(colour::WOBJLOG);
        let windows = colour::WindowRegs {
            wh: window,
            w12sel: self.reg(colour::W12SEL),
            w34sel: self.reg(colour::W34SEL),
            wobjsel,
            wbglog: self.reg(colour::WBGLOG),
            wobjlog,
        };
        let tmw = self.reg(colour::TMW);
        let tsw = self.reg(colour::TSW);
        let fixed = self.fixed_colour;
        let backdrop = cgram_word(&self.cgram, 0);
        let mode = bgmode & 0x07;
        let hires = matches!(mode, 5 | 6);
        let sub_layers = colour::subscreen_layers_on(cgwsel);
        let direct = colour::direct_colour_on(cgwsel);
        let layers = self.bg_layers(mode);
        // Mode 7: this line's plane pixels, from the mode 7 registers.
        let plane = if (bgmode & 0x07) == 7 {
            Some(self.m7.row(self.vram.as_slice(), self.reg(M7SEL), line))
        } else {
            None
        };
        let order: &[Step] = match mode {
            7 => &ORDER_MODE7,
            0 => &ORDER_MODE0,
            2..=6 => &ORDER_MODE34,
            // BG3 in front is mode 1 only: snes9x sets BG3Priority for $2105 & 0x0F == 0x09.
            1 if (bgmode & BGMODE_BG3_TOP) != 0 => &ORDER_BG3_TOP,
            _ => &ORDER_NORMAL,
        };
        // All reads of `self` happen above. The fields borrowed below are
        // disjoint, so the compiler lets them coexist.
        let vram = self.vram.as_slice();
        let oam = self.oam.as_slice();
        // Overflow flags are frame state (STAT77). They are set for every
        // visible line, before the forced-blank and mode checks below.
        let listed = sprites::sprites_on_line(oam, sprites::size_select(obsel), line);
        self.range_over |= listed.range_over;
        self.time_over |= listed.time_over;
        let cgram = &self.cgram;
        let row = line * FB_WIDTH * 2;
        let fb = &mut self.fb[row..row + FB_WIDTH * 2];
        if (inidisp & 0x80) != 0 {
            fb.fill(0);
            return;
        }
        let obj = obj_line_pixels(oam, vram, obsel, line, &listed);
        let settings = MathSettings {
            cgwsel,
            cgadsub,
            fixed,
            sub_layers,
        };
        // Pass 1: resolve every logical pixel. Pass 2 writes output columns,
        // because a hi-res even column needs its right-hand neighbour.
        let mut line_px = [Resolved::EMPTY; LINE_WIDTH];
        for (x, slot) in line_px.iter_mut().enumerate() {
            let raw = layers.map(|layer| layer.and_then(|l| l.sample_offset(vram, x, line)));
            let raw = mode7_override(raw, plane.as_ref(), x, direct);
            let in_window = colour::in_math_window(x, window, wobjsel, wobjlog);
            // Window masks: a layer clipped at this pixel is removed from the
            // screen that its TMW (main) or TSW (sub) bit selects.
            let clipped = colour::clipped_layers(x, &windows);
            let main_allowed = main_mask & !(clipped & tmw);
            let sub_allowed = sub_mask & !(clipped & tsw);
            let (source, word) = match front_pixel(&raw, obj[x], order, main_allowed) {
                Some((source, pixel_colour)) => (source, colour_word(cgram, pixel_colour)),
                None => (Source::Backdrop, backdrop),
            };
            // Hi-res always draws the subscreen: its even columns show it even
            // when CGWSEL bit 1 keeps it out of colour math.
            let sub = if sub_layers || hires {
                front_pixel(&raw, obj[x], order, sub_allowed)
            } else {
                None
            };
            *slot = Resolved {
                source,
                word,
                forced_black: colour::force_black(cgwsel, in_window),
                in_window,
                sub_layer: sub_layers && sub.is_some(),
                sub_word: match sub {
                    Some((_, pixel_colour)) => colour_word(cgram, pixel_colour),
                    None => backdrop,
                },
            };
        }
        for (x, px) in line_px.iter().enumerate() {
            let out = scaled(settings.odd(px), brightness);
            put_pixel(fb, 2 * x + 1, out);
            if !hires {
                put_pixel(fb, 2 * x, out);
            }
        }
        if hires {
            // Column 0 pairs subscreen pixel 0 with main pixel 0.
            put_pixel(
                fb,
                0,
                scaled(settings.even(&line_px[0], line_px[0].sub_word), brightness),
            );
            // Column 2N+2 pairs subscreen pixel N+1 with main pixel N.
            for (x, pair) in line_px.windows(2).enumerate() {
                let out = scaled(settings.even(&pair[0], pair[1].sub_word), brightness);
                put_pixel(fb, 2 * x + 2, out);
            }
        }
    }

    /// Background layers for `mode`, BG1 to BG4. Mode 0: four 2bpp layers, each
    /// with its own 32-colour CGRAM block (snes9x DO_BG palettes 0, 32, 64, 96).
    /// Mode 1: BG1 and BG2 4bpp, BG3 2bpp. Modes 3 and 4: BG1 8bpp, then BG2 4bpp
    /// (mode 3) or 2bpp (mode 4). Mode 5: BG1 4bpp, BG2 2bpp. Mode 6: BG1 4bpp
    /// with offset-per-tile. Mode 7 supplies its own plane.
    fn bg_layers(&self, mode: u8) -> [Option<Layer>; 4] {
        let bgmode = self.reg(BGMODE);
        let nba12 = self.reg(BG12NBA);
        let nba34 = self.reg(BG34NBA);
        let scroll = self.scroll_values();
        let screens = [
            self.reg(BG1SC),
            self.reg(BG2SC),
            self.reg(BG3SC),
            self.reg(BG4SC),
        ];
        let chars = [
            nibble_base(nba12 & 0x0F),
            nibble_base(nba12 >> 4),
            nibble_base(nba34 & 0x0F),
            nibble_base(nba34 >> 4),
        ];
        let big = [
            BGMODE_BG1_BIG,
            BGMODE_BG2_BIG,
            BGMODE_BG3_BIG,
            BGMODE_BG4_BIG,
        ];
        let direct = colour::direct_colour_on(self.reg(colour::CGWSEL));
        let hires = matches!(mode, 5 | 6);
        let layer = |n: usize, bpp: u8, cgram_base: u8| Layer {
            bpp,
            screen: screens[n],
            char_base: chars[n],
            big_tiles: (bgmode & big[n]) != 0,
            hires,
            hscroll: scroll[2 * n],
            vscroll: scroll[2 * n + 1],
            cgram_base,
            direct: bpp == 8 && direct,
            offset: None,
        };
        // Offset-per-tile (snes9x DO_BG offset flag): modes 2, 4 and 6 set it
        // for BG1 and BG2, reading BG3 as the table. The vertical row is 8 lines
        // lower in mode 2 and 6 (voffoff), and the same row in mode 4.
        let opt = |n: usize, bpp: u8, row_delta: usize| {
            let mut l = layer(n, bpp, 0);
            l.offset = Some(offset::Table {
                screen: screens[2],
                hscroll: scroll[4],
                vscroll: scroll[5],
                enable: 0x2000 << n,
                row_delta,
                vertical_in_entry: row_delta == 0,
                big: (bgmode & BGMODE_BG3_BIG) != 0,
            });
            l
        };
        match mode {
            0 => [
                Some(layer(0, 2, 0)),
                Some(layer(1, 2, 32)),
                Some(layer(2, 2, 64)),
                Some(layer(3, 2, 96)),
            ],
            1 => [
                Some(layer(0, 4, 0)),
                Some(layer(1, 4, 0)),
                Some(layer(2, 2, 0)),
                None,
            ],
            2 => [Some(opt(0, 4, 8)), Some(opt(1, 4, 8)), None, None],
            3 => [Some(layer(0, 8, 0)), Some(layer(1, 4, 0)), None, None],
            4 => [Some(opt(0, 8, 0)), Some(opt(1, 2, 0)), None, None],
            5 => [Some(layer(0, 4, 0)), Some(layer(1, 2, 0)), None, None],
            6 => [Some(opt(0, 4, 8)), None, None, None],
            _ => [None; 4],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BG3VOFS: u16 = 0x2112;

    /// Solid 4bpp tile of one colour index. Planes 0-1 fill the first 8 words
    /// and planes 2-3 fill the last 8.
    fn solid_4bpp(index: u8) -> [u16; 16] {
        let plane = |bit: u8| if (index & bit) != 0 { 0x00FFu16 } else { 0 };
        let low = plane(1) | (plane(2) << 8);
        let high = plane(4) | (plane(8) << 8);
        let mut words = [low; 16];
        for word in &mut words[8..] {
            *word = high;
        }
        words
    }

    /// Only pixel column 0 is opaque (colour 1), in every row.
    fn left_column_tile() -> [u16; 16] {
        let mut words = [0u16; 16];
        for word in &mut words[..8] {
            *word = 0x0080;
        }
        words
    }

    /// Only row 0 is opaque (colour 1), in all eight columns.
    fn top_row_tile() -> [u16; 16] {
        let mut words = [0u16; 16];
        words[0] = 0x00FF;
        words
    }

    fn poke_words(p: &mut Ppu, byte_addr: usize, words: &[u16]) {
        for (i, word) in words.iter().enumerate() {
            let at = byte_addr + i * 2;
            p.vram.bytes_mut()[at..at + 2].copy_from_slice(&word.to_le_bytes());
        }
    }

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    /// Writes one OAM entry through the ports. Indices below 64 keep the byte
    /// address in the low byte, which is all these tests need. Call while the
    /// screen is forced blank, because OAM writes are blocked otherwise.
    fn put_sprite(p: &mut Ppu, index: usize, x: u8, y: u8, tile: u8, attr: u8) {
        p.write(OAMADDH, 0);
        p.write(OAMADDL, (index * 4) as u8);
        for byte in [x, y, tile, attr] {
            p.write(OAMDATA, byte);
        }
    }

    fn mode1(p: &mut Ppu) {
        p.write(INIDISP, 0x0F);
        p.write(BGMODE, 0x01);
        p.write(MAIN_SCREEN_ENABLE, 0x07);
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    #[test]
    fn mode1_fills_the_backdrop_where_layers_are_transparent() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
        assert_eq!(pixel(&p, 255, 0), 0x7C00);
    }

    #[test]
    fn tm_selects_which_background_layers_are_drawn() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        set_colour(&mut p, 17, 0x03E0);
        p.write(BG1SC, 0x00);
        p.write(BG2SC, 0x04);
        p.write(BG12NBA, 0x31);
        poke_words(&mut p, 0x0000, &[0x0001]);
        poke_words(&mut p, 0x0800, &[0x0401]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        poke_words(&mut p, 0x6000 + 32, &solid_4bpp(1));
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
        p.write(MAIN_SCREEN_ENABLE, 0x02);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
        p.write(MAIN_SCREEN_ENABLE, 0x00);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
    }

    #[test]
    fn bg1_tile_renders_with_its_palette_and_char_base() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        // Palette 2, colour index 5: CGRAM entry 2 * 16 + 5 = 37.
        set_colour(&mut p, 37, 0x001F);
        p.write(BG12NBA, 0x01); // BG1 characters at $2000
                                // Map entry 0: tile 1, palette 2.
        poke_words(&mut p, 0x0000, &[0x0001 | (2 << 10)]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(5));
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
        assert_eq!(pixel(&p, 7, 0), 0x001F);
        // Entry 1 is tile 0, which is empty: transparent.
        assert_eq!(pixel(&p, 8, 0), 0x7C00);
        // Row 8 reads map entry 32, also empty.
        p.render_line(8);
        assert_eq!(pixel(&p, 0, 8), 0x7C00);
    }

    #[test]
    fn tile_flips_mirror_horizontal_and_vertical() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 3, 0x03E0);
        set_colour(&mut p, 15, 0x001F);
        p.write(BG12NBA, 0x01);
        // Tile 0: colour 3 in the left four columns of every row.
        let mut stripes = [0u16; 16];
        for word in &mut stripes[..8] {
            *word = 0xF0F0;
        }
        poke_words(&mut p, 0x2000, &stripes);
        // Tile 1: colour 15 across the top row only.
        let mut top_row = [0u16; 16];
        top_row[0] = 0xFFFF;
        top_row[8] = 0xFFFF;
        poke_words(&mut p, 0x2000 + 32, &top_row);
        // Plain entry 0: stripes on the left.
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
        assert_eq!(pixel(&p, 7, 0), 0x7C00);
        // Horizontal flip moves the stripes to the right.
        poke_words(&mut p, 0x0000, &[0x4000]);
        p.render_line(1);
        assert_eq!(pixel(&p, 0, 1), 0x7C00);
        assert_eq!(pixel(&p, 7, 1), 0x03E0);
        // Output row r reads BG line r + 1 (BG_LINE_OFFSET). VOFS 1023 is -1 in
        // 10 bits, so output row r reads tile row r, as this test was written.
        p.write(0x210E, 0xFF); // BG1VOFS low
        p.write(0x210E, 0x03); // BG1VOFS high: 1023
                               // Vertical flip on tile 1 moves its top row to the bottom.
        poke_words(&mut p, 0x0000, &[0x8001]);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
        p.render_line(7);
        assert_eq!(pixel(&p, 0, 7), 0x001F);
    }

    #[test]
    fn sixteen_by_sixteen_tiles_use_four_subtiles() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(BGMODE, 0x11); // mode 1, BG1 uses 16x16 tiles
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        p.write(BG12NBA, 0x01);
        // Entry 0 is tile 0. Its subtiles are 0, 1, 16, 17. Only tile 1 is
        // opaque, so only the top-right quarter shows colour.
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        p.render_line(2);
        assert_eq!(pixel(&p, 12, 2), 0x001F);
        assert_eq!(pixel(&p, 2, 2), 0x7C00);
        // The bottom half reads tiles 16 and 17, which are empty.
        p.render_line(10);
        assert_eq!(pixel(&p, 12, 10), 0x7C00);
    }

    #[test]
    fn bg3_sits_on_top_when_bgmode_bit_3_is_set() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(BGMODE, 0x09); // mode 1 with BG3 on top
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        set_colour(&mut p, 5, 0x03E0);
        // BG1: entries 0 and 1 are tile 1 with high priority.
        p.write(BG12NBA, 0x01);
        poke_words(&mut p, 0x0000, &[0x2001, 0x2001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        // BG3: map at $0800, characters at $4000. Entry 0 is tile 1, palette 1,
        // high priority (bit 13).
        p.write(BG3SC, 0x04);
        p.write(BG34NBA, 0x02);
        poke_words(&mut p, 0x0800, &[0x2001 | (1 << 10)]);
        poke_words(&mut p, 0x4000 + 16, &[0x00FFu16; 8]);
        p.write(MAIN_SCREEN_ENABLE, 0x03);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
        p.write(MAIN_SCREEN_ENABLE, 0x07);
        p.render_line(0);
        // High-priority BG3 is in front of high-priority BG1.
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
        // BG3 entry 1 is empty, so BG1 shows through.
        assert_eq!(pixel(&p, 8, 0), 0x001F);
        // Same tile at low priority: BG1's high-priority tile is in front.
        poke_words(&mut p, 0x0800, &[0x0001 | (1 << 10)]);
        p.render_line(1);
        assert_eq!(pixel(&p, 0, 1), 0x001F);
    }

    #[test]
    fn high_priority_beats_low_and_bg1_beats_bg2_at_equal_priority() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        set_colour(&mut p, 2, 0x03E0);
        p.write(BG12NBA, 0x31); // BG1 at $2000, BG2 at $6000
        p.write(BG2SC, 0x04);
        // BG1 entry 0: tile 1, low priority.
        poke_words(&mut p, 0x0000, &[0x0001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        // BG2 entry 0 (map at $0800): tile 1, high priority, so it wins.
        poke_words(&mut p, 0x0800, &[0x2001]);
        poke_words(&mut p, 0x6000 + 32, &solid_4bpp(2));
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
        // Both low priority: BG1 is in front of BG2.
        poke_words(&mut p, 0x0800, &[0x0001]);
        p.render_line(1);
        assert_eq!(pixel(&p, 0, 1), 0x001F);
    }

    #[test]
    fn brightness_scales_every_channel() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(INIDISP, 0x07);
        set_colour(&mut p, 0, 0x7FFF);
        p.render_line(0);
        // 31 * 7 / 15 = 14 in each channel.
        assert_eq!(pixel(&p, 0, 0), 14 | (14 << 5) | (14 << 10));
    }

    #[test]
    fn forced_blank_outputs_black_whatever_the_layers_hold() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7FFF);
        p.write(INIDISP, 0x8F);
        p.render_line(0);
        assert_eq!(pixel(&p, 128, 0), 0x0000);
    }

    #[test]
    fn scroll_registers_combine_low_then_high_bytes() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        p.write(BG12NBA, 0x01);
        // Entry 1 is opaque; entry 0 is empty.
        poke_words(&mut p, 0x0002, &[0x0001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        // BG1HOFS ($210D): low byte first, then bits 1-0 of the high byte.
        // 0x108 = 264, which is 8 pixels into the 256-pixel map.
        p.write(BG1HOFS, 0x08);
        p.write(BG1HOFS, 0x01);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
        assert_eq!(pixel(&p, 8, 0), 0x7C00);
    }

    #[test]
    fn wide_map_puts_the_second_column_at_0x800() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        p.write(BG12NBA, 0x01);
        p.write(BG1SC, 0x01); // base $0000, 64 tiles wide
                              // Opaque entry at tile column 32, which is the second screen at $0800.
        poke_words(&mut p, 0x0800, &[0x0001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        // Scroll 256 pixels right, so pixel 0 reads column 32.
        p.write(BG1HOFS, 0x00);
        p.write(BG1HOFS, 0x01);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
    }

    #[test]
    fn tall_map_puts_the_second_row_at_0x800() {
        let mut p = Ppu::default();
        mode1(&mut p);
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        p.write(BG12NBA, 0x01);
        p.write(BG1SC, 0x02); // base $0000, 32 tiles wide, 64 tiles tall
                              // Opaque entry in the lower screen: tile row 32, column 0. In a
                              // 32x64 map the lower screen follows at +$0800.
        poke_words(&mut p, 0x0800, &[0x0001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        // Vertical scroll of 256 lines: line 0 reads tile row 32.
        p.write(0x210E, 0x00); // BG1VOFS low
        p.write(0x210E, 0x01); // BG1VOFS high
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
    }

    #[test]
    fn vram_and_oam_writes_need_vblank_or_forced_blank() {
        let mut p = Ppu::default();
        // Power-on is forced blank, so this write lands.
        p.write(VMADDL, 0x00);
        p.write(VMDATAL, 0xAB);
        assert_eq!(p.vram()[0], 0xAB);
        // Leaving forced blank outside V-blank closes the window.
        p.write(INIDISP, 0x0F);
        p.write(VMDATAL, 0xCD);
        assert_eq!(p.vram()[2], 0x00);
        p.write(OAMADDL, 0x00);
        p.write(OAMDATA, 0x11);
        p.write(OAMDATA, 0x22);
        assert_eq!(p.oam()[0], 0x00);
        assert_eq!(p.oam()[1], 0x00);
        // V-blank reopens the window.
        p.set_in_vblank(true);
        p.write(OAMADDL, 0x00);
        p.write(OAMDATA, 0x33);
        p.write(OAMDATA, 0x44);
        assert_eq!(p.oam()[0], 0x33);
        assert_eq!(p.oam()[1], 0x44);
        p.write(VMADDL, 0x05);
        p.write(VMDATAL, 0xCD);
        assert_eq!(p.vram()[10], 0xCD);
    }

    #[test]
    fn render_state_round_trips() {
        let mut p = Ppu::default();
        p.write(BG1HOFS, 0x34); // sets the shared scroll latch
        p.write(BG3VOFS, 0x12);
        p.write(BG3VOFS, 0x03);
        p.set_in_vblank(true);
        let mut w = StateWriter::new();
        p.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let loaded = match Ppu::parse(&mut r) {
            Ok(ppu) => ppu,
            Err(_) => panic!("saved PPU state should parse"),
        };
        assert_eq!(loaded, p);
        assert_eq!(loaded.scroll[5], 0x312);
        assert_eq!(loaded.scroll_latch, 0x03);
    }

    #[test]
    fn fixed_colour_adds_to_the_backdrop_only_inside_the_math_window() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x00); // backdrop only on the main screen
        set_colour(&mut p, 0, 0x0000);
        p.write(COLDATA, 0x33); // fixed colour: red 19
        p.write(colour::CGADSUB, 0x20); // math on the backdrop
        p.write(colour::CGWSEL, 0x12); // math inside the math window only
        p.write(colour::WOBJSEL, 0x23); // window 1 inside, so math inside the window
        p.write(colour::WH0, 62);
        p.write(colour::WH1, 194);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0);
        assert_eq!(pixel(&p, 128, 0), 19);
    }

    #[test]
    fn subscreen_layer_replaces_the_fixed_colour() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x00);
        p.write(SUB_SCREEN_ENABLE, 0x01); // BG1 on the subscreen
        set_colour(&mut p, 0, 0x0000);
        set_colour(&mut p, 1, 0x001F);
        p.write(COLDATA, 0x2A); // fixed colour: red 10, hidden by the BG1 pixel
        p.write(colour::CGWSEL, 0x02); // subscreen layers on, math always
        p.write(colour::CGADSUB, 0x20); // math on the backdrop
        p.write(BG12NBA, 0x01);
        poke_words(&mut p, 0x0000, &[0x0001]);
        poke_words(&mut p, 0x2000 + 32, &solid_4bpp(1));
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
    }

    #[test]
    fn half_is_ignored_on_a_transparent_subscreen_only_when_subscreen_layers_are_on() {
        let mut p = Ppu::default();
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x00);
        p.write(COLDATA, 0x33); // fixed colour: red 19
        p.write(colour::CGADSUB, 0x60); // math on the backdrop, halved
                                        // Subscreen layers off: the fixed colour counts as a pixel and is halved.
        p.write(colour::CGWSEL, 0x00);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 9);
        // Subscreen layers on but empty: the fixed colour is not halved.
        p.write(colour::CGWSEL, 0x02);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 19);
    }

    #[test]
    fn sprite_pixel_shows_over_backdrop_only_when_tm_bit_4_is_set() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        poke_words(&mut p, 0x0020, &solid_4bpp(1));
        put_sprite(&mut p, 0, 10, 0, 1, 0x00);
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0x001F);
        assert_eq!(pixel(&p, 9, 0), 0x7C00);
        assert_eq!(pixel(&p, 18, 0), 0x7C00);
        // Sprite 1 is tile 0 (empty) at the origin: transparent.
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
        p.write(MAIN_SCREEN_ENABLE, 0x00);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0x7C00);
    }

    #[test]
    fn sprite_tile_flips_mirror_the_tile() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        poke_words(&mut p, 0x0020, &left_column_tile());
        poke_words(&mut p, 0x0040, &top_row_tile());
        put_sprite(&mut p, 0, 10, 0, 1, 0x00);
        put_sprite(&mut p, 1, 40, 0, 1, 0x40); // horizontal flip
        put_sprite(&mut p, 2, 70, 0, 2, 0x80); // vertical flip
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0x001F);
        assert_eq!(pixel(&p, 17, 0), 0x7C00);
        assert_eq!(pixel(&p, 40, 0), 0x7C00);
        assert_eq!(pixel(&p, 47, 0), 0x001F);
        // Vertical flip: the opaque top row of tile 2 appears at the bottom.
        assert_eq!(pixel(&p, 70, 0), 0x7C00);
        p.render_line(7);
        assert_eq!(pixel(&p, 70, 7), 0x001F);
        assert_eq!(pixel(&p, 77, 7), 0x001F);
    }

    /// Mode 1 scene with one BG1 pixel at (0, 0) and one sprite pixel at the
    /// same spot, both colour index 1. Returns the pixel at (0, 0).
    fn priority_pixel(bg_entry: u16, attr: u8) -> u16 {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        set_colour(&mut p, 129, 0x03E0);
        poke_words(&mut p, 0x2020, &solid_4bpp(1)); // BG1 tile 1
        poke_words(&mut p, 0x4020, &solid_4bpp(1)); // sprite tile 1 with OBSEL 1
        p.write(BG12NBA, 0x01);
        poke_words(&mut p, 0x0000, &[bg_entry]);
        p.write(OBSEL, 0x01);
        put_sprite(&mut p, 0, 0, 0, 1, attr);
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x11);
        p.render_line(0);
        pixel(&p, 0, 0)
    }

    #[test]
    fn sprite_priority_sits_between_bg1_priority_levels() {
        // Low-priority BG1: sprites at priority 2 and 3 are in front.
        assert_eq!(priority_pixel(0x0001, 0x30), 0x03E0);
        assert_eq!(priority_pixel(0x0001, 0x20), 0x03E0);
        // Sprite at priority 0 is behind BG1's low-priority pixel.
        assert_eq!(priority_pixel(0x0001, 0x00), 0x001F);
        // High-priority BG1: sprite at priority 2 is behind it.
        assert_eq!(priority_pixel(0x2001, 0x20), 0x001F);
        // Sprite at priority 3 is in front of it.
        assert_eq!(priority_pixel(0x2001, 0x30), 0x03E0);
    }

    /// Two sprites at x = 10: the first at OAM index 0 uses `first_tile`, the
    /// second uses tile 2. Returns the pixel at (10, 0).
    fn overlap_pixel(first_tile: u8) -> u16 {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        set_colour(&mut p, 130, 0x03E0);
        poke_words(&mut p, 0x0020, &solid_4bpp(1));
        poke_words(&mut p, 0x0040, &solid_4bpp(2));
        put_sprite(&mut p, 0, 10, 0, first_tile, 0x00);
        put_sprite(&mut p, 1, 10, 0, 2, 0x00);
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.render_line(0);
        pixel(&p, 10, 0)
    }

    #[test]
    fn lowest_oam_index_with_an_opaque_pixel_wins() {
        // Tile 0 is empty, so sprite 1 shows through sprite 0.
        assert_eq!(overlap_pixel(0), 0x03E0);
        // Sprite 0 is opaque and in front.
        assert_eq!(overlap_pixel(1), 0x001F);
    }

    #[test]
    fn sixteen_by_sixteen_sprite_reads_four_parts_in_order() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        set_colour(&mut p, 130, 0x03E0);
        poke_words(&mut p, 0x0020, &solid_4bpp(1)); // part (0, 0): tile 1
        poke_words(&mut p, 0x0040, &solid_4bpp(2)); // part (1, 0): tile 2
        put_sprite(&mut p, 0, 10, 0, 1, 0x00);
        // Sprite 0 is large: bit 1 of the first high-table byte (OBJ0 size).
        p.oam.bytes_mut()[0x200] = 0x02;
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0x001F);
        assert_eq!(pixel(&p, 17, 0), 0x001F);
        assert_eq!(pixel(&p, 18, 0), 0x03E0);
        // Line 8 is the second part row: tile 17 is empty.
        p.render_line(8);
        assert_eq!(pixel(&p, 10, 8), 0x7C00);
        assert_eq!(pixel(&p, 18, 8), 0x7C00);
    }

    #[test]
    fn sprite_names_use_obsel_base_and_tile_bit_8() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        // OBSEL bits 2-0 = 1: name base $4000. Tile 100h starts at base + $2000.
        poke_words(&mut p, 0x6000, &solid_4bpp(1));
        p.write(OBSEL, 0x01);
        put_sprite(&mut p, 0, 10, 0, 0x00, 0x01); // attr bit 0 = tile bit 8
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0x001F);
    }

    #[test]
    fn sprite_colour_math_applies_only_to_palettes_4_to_7() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x0000); // palette 0, index 1
        set_colour(&mut p, 193, 0x0000); // palette 4, index 1 (0x80 | 4 << 4 | 1)
        poke_words(&mut p, 0x0020, &solid_4bpp(1));
        put_sprite(&mut p, 0, 10, 0, 1, 0x00); // palette 0
        put_sprite(&mut p, 1, 40, 0, 1, 0x08); // palette 4 (attr bits 3-1)
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.write(COLDATA, 0x28); // fixed colour: red 8
        p.write(colour::CGADSUB, 0x10); // sprite math
        p.write(colour::CGWSEL, 0x00); // math always, subscreen layers off
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0);
        assert_eq!(pixel(&p, 40, 0), 8);
    }

    #[test]
    fn forced_blank_hides_sprites() {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 129, 0x001F);
        poke_words(&mut p, 0x0020, &solid_4bpp(1));
        put_sprite(&mut p, 0, 10, 0, 1, 0x00);
        mode1(&mut p);
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.write(INIDISP, 0x8F);
        p.render_line(0);
        assert_eq!(pixel(&p, 10, 0), 0);
    }

    #[test]
    fn range_flag_is_set_by_a_33rd_sprite_and_cleared_when_vblank_ends() {
        // Power-on OAM is all zero, so all 128 sprites sit at Y=0 and cover line 0.
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.render_line(0);
        assert!(p.range_over);
        assert!(!p.time_over);
        p.set_in_vblank(true);
        assert!(p.range_over, "flags hold through V-blank");
        p.set_in_vblank(false);
        assert!(
            !p.range_over && !p.time_over,
            "flags clear when V-blank ends"
        );
    }

    #[test]
    fn time_flag_is_set_by_the_eighteenth_large_sprite_on_a_line() {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        {
            let oam = p.oam.bytes_mut();
            for index in 0..128 {
                if index < 18 {
                    oam[0x200 + index / 4] |= 2 << ((index % 4) * 2);
                } else {
                    oam[index * 4 + 1] = 100;
                }
            }
        }
        p.render_line(0);
        assert!(p.time_over);
        assert!(!p.range_over);
    }

    #[test]
    fn overflow_flags_are_set_on_forced_blank_lines() {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x8F);
        p.render_line(0);
        assert!(p.range_over);
        assert_eq!(pixel(&p, 10, 0), 0);
    }

    #[test]
    fn overflow_flags_round_trip_through_the_state() {
        use crate::state::{StateReader, StateWriter};
        let p = Ppu {
            range_over: true,
            time_over: true,
            ..Ppu::default()
        };
        let mut w = StateWriter::new();
        p.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let Ok(q) = Ppu::parse(&mut r) else {
            panic!("parse failed");
        };
        assert!(q.range_over && q.time_over);
    }
}

#[cfg(test)]
mod bg_line_offset_tests {
    use super::*;

    const CHAR_BASE: usize = 0x2000;

    fn make_layer(vscroll: u16) -> Layer {
        Layer {
            bpp: 4,
            screen: 0x00,
            char_base: CHAR_BASE,
            big_tiles: false,
            hires: false,
            hscroll: 0,
            vscroll,
            cgram_base: 0,
            direct: false,
            offset: None,
        }
    }

    /// Writes one little-endian VRAM word.
    fn put_word(vram: &mut [u8], addr: usize, word: u16) {
        let [low, high] = word.to_le_bytes();
        vram[addr] = low;
        vram[addr + 1] = high;
    }

    /// VRAM with tile 1 solid colour index 1, and map row `row` holding tile 1
    /// across its 32 entries. Every other map entry is tile 0, which is empty.
    fn vram_with_solid_row(row: usize) -> Vec<u8> {
        let mut vram = vec![0u8; 0x10000];
        for fy in 0..8 {
            // Plane 0 of tile 1, row fy: all eight pixels set.
            put_word(&mut vram, CHAR_BASE + 32 + fy * 2, 0x00FF);
        }
        for tx in 0..32 {
            put_word(&mut vram, row * 64 + tx * 2, 1);
        }
        vram
    }

    #[test]
    fn output_row_seven_reads_bg_line_eight() {
        // Map row 1 covers BG lines 8-15. Output row 7 reads line 8, which is
        // opaque. Output row 6 reads line 7, which is still tile row 0 (empty).
        let vram = vram_with_solid_row(1);
        let layer = make_layer(0);
        assert!(layer.sample(&vram, 0, 7).is_some());
        assert!(layer.sample(&vram, 0, 6).is_none());
    }

    #[test]
    fn minus_one_scroll_puts_map_row_zero_on_output_row_zero() {
        // A vertical scroll of 255 is -1 in a 256-line map. Output row 0 reads
        // line 0 + 1 + 255, which wraps to 0, so it shows map row 0.
        let vram = vram_with_solid_row(0);
        let layer = make_layer(255);
        assert!(layer.sample(&vram, 0, 0).is_some());
    }
}

#[cfg(test)]
mod mode7_render_tests {
    use super::*;

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    /// Writes a mode 7 register pair: the low byte first, then the high byte.
    fn set_pair(p: &mut Ppu, addr: u16, value: u16) {
        p.write(addr, value as u8);
        p.write(addr, (value >> 8) as u8);
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    /// Identity matrix, mode 7, plane enabled on the main screen.
    fn plane_scene() -> Ppu {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x7C00);
        set_pair(&mut p, M7A, 0x0100);
        set_pair(&mut p, M7D, 0x0100);
        p.write(BGMODE, 0x07);
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        p
    }

    #[test]
    fn mode7_plane_draws_over_the_backdrop() {
        let mut p = plane_scene();
        set_colour(&mut p, 5, 0x001F);
        // Plane pixel (0, 1): tile 0, column 0, row 1 -> VRAM byte 1 + 16.
        p.vram.bytes_mut()[17] = 5;
        p.write(INIDISP, 0x0F);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x001F);
        assert_eq!(pixel(&p, 1, 0), 0x7C00);
    }

    /// Sprite 0 at (0, 0), tile 1, colour 1, with the given OAM attribute, over
    /// the plane pixel at (0, 0) (colour 5). Returns the pixel at (0, 0).
    fn sprite_over_plane(attr: u8) -> u16 {
        let mut p = plane_scene();
        set_colour(&mut p, 5, 0x001F);
        set_colour(&mut p, 129, 0x03E0);
        p.vram.bytes_mut()[17] = 5;
        // Sprite tile 1 at OBSEL base 0: 4bpp, plane 0 set on row 0.
        p.vram.bytes_mut()[0x20] = 0xFF;
        p.write(OAMADDH, 0);
        p.write(OAMADDL, 0);
        for byte in [0x00, 0x00, 0x01, attr] {
            p.write(OAMDATA, byte);
        }
        p.write(MAIN_SCREEN_ENABLE, 0x11);
        p.write(INIDISP, 0x0F);
        p.render_line(0);
        pixel(&p, 0, 0)
    }

    #[test]
    fn sprites_sort_against_the_mode7_plane_by_priority() {
        // Priority 2 (depth 44) is above the plane (39); priority 0 (36) is below.
        assert_eq!(sprite_over_plane(0x20), 0x03E0);
        assert_eq!(sprite_over_plane(0x00), 0x001F);
    }

    fn origin_pixel_with_window(wh0: u8, wh1: u8, tmw: u8) -> u16 {
        let mut p = plane_scene();
        set_colour(&mut p, 5, 0x001F);
        p.vram.bytes_mut()[17] = 5; // plane pixel at (0, 0), index 5, as in sprite_over_plane
        p.write(INIDISP, 0x0F);
        p.write(colour::W12SEL, 0x02); // BG1 window 1 inside
        p.write(colour::WH0, wh0);
        p.write(colour::WH1, wh1);
        p.write(colour::TMW, tmw);
        p.render_line(0);
        pixel(&p, 0, 0)
    }

    #[test]
    fn tmw_clips_the_mode7_plane_inside_window_one_only() {
        // No mask: the plane shows at (0, 0).
        assert_eq!(origin_pixel_with_window(0, 3, 0x00), 0x001F);
        // Window 1 covers x 0..=3 and TMW bit 0 is set: the plane is removed
        // and the backdrop (CGRAM 0, 0x7C00) shows.
        assert_eq!(origin_pixel_with_window(0, 3, 0x01), 0x7C00);
        // Window 1 covers x 4..=10, so x 0 is outside it: the plane still shows.
        assert_eq!(origin_pixel_with_window(4, 10, 0x01), 0x001F);
    }
}

#[cfg(test)]
mod window_mask_render_tests {
    use super::*;

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    /// Backdrop black, and one 8x8 sprite at (0, 0) with tile 1 solid on row 0.
    /// Its pixels use CGRAM 129 (palette 0, colour 1), which is green.
    fn sprite_scene() -> Ppu {
        let mut p = Ppu::default();
        set_colour(&mut p, 0, 0x0000);
        set_colour(&mut p, 129, 0x03E0);
        p.vram.bytes_mut()[0x20] = 0xFF;
        p.write(OAMADDH, 0);
        p.write(OAMADDL, 0);
        for byte in [0x00, 0x00, 0x01, 0x00] {
            p.write(OAMDATA, byte);
        }
        p.write(BGMODE, 0x01);
        p.write(INIDISP, 0x0F);
        p
    }

    #[test]
    fn object_shows_on_the_main_screen_inside_window_one_when_tmw_is_clear() {
        let mut p = sprite_scene();
        p.write(MAIN_SCREEN_ENABLE, 0x10); // sprites on the main screen
        p.write(colour::WH0, 0);
        p.write(colour::WH1, 3); // window 1 covers x 0..=3
        p.write(colour::WOBJSEL, 0x02); // window 1 inside, for sprites
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
        assert_eq!(pixel(&p, 3, 0), 0x03E0);
    }

    #[test]
    fn object_is_hidden_on_the_main_screen_inside_window_one_when_tmw_is_set() {
        let mut p = sprite_scene();
        p.write(MAIN_SCREEN_ENABLE, 0x10);
        p.write(colour::WH0, 0);
        p.write(colour::WH1, 3);
        p.write(colour::WOBJSEL, 0x02);
        p.write(colour::TMW, 0x10); // sprites clipped inside window 1
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x0000);
        assert_eq!(pixel(&p, 3, 0), 0x0000);
        assert_eq!(pixel(&p, 4, 0), 0x03E0);
    }

    #[test]
    fn object_is_removed_from_the_subscreen_inside_window_one_when_tsw_is_set() {
        let mut p = sprite_scene();
        p.write(MAIN_SCREEN_ENABLE, 0x00); // backdrop only on the main screen
        p.write(SUB_SCREEN_ENABLE, 0x10); // sprites on the subscreen
        p.write(colour::CGWSEL, 0x02); // subscreen layers on, math always
        p.write(colour::CGADSUB, 0x20); // add on the backdrop
        p.write(colour::WH0, 0);
        p.write(colour::WH1, 3);
        p.write(colour::WOBJSEL, 0x02);
        p.write(colour::TSW, 0x10); // sprites clipped on the subscreen inside window 1
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x0000);
        assert_eq!(pixel(&p, 4, 0), 0x03E0);
    }
}

#[cfg(test)]
mod mode0_render_tests {
    use super::*;

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    /// Writes one tilemap entry as a little-endian VRAM word.
    fn put_entry(p: &mut Ppu, addr: usize, entry: u16) {
        let [low, high] = entry.to_le_bytes();
        p.vram.bytes_mut()[addr] = low;
        p.vram.bytes_mut()[addr + 1] = high;
    }

    /// Mode 0 at full brightness, backdrop black. Tile 1 is a solid 2bpp tile
    /// of colour index 1 at VRAM 0x10. Every BG uses character base 0.
    fn scene() -> Ppu {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(BGMODE, 0x00);
        p.write(BG12NBA, 0x00);
        p.write(BG34NBA, 0x00);
        set_colour(&mut p, 0, 0x0000);
        for fy in 0..8 {
            p.vram.bytes_mut()[0x10 + fy * 2] = 0xFF; // plane 0 set, plane 1 clear
        }
        p
    }

    #[test]
    fn mode0_bg2_colour_comes_from_cgram_block_32() {
        let mut p = scene();
        set_colour(&mut p, 1, 0x001F); // BG1's block; must not be used
        set_colour(&mut p, 33, 0x7C00); // BG2 block 32 + index 1
        p.write(BG2SC, 0x04); // BG2 map at 0x0800
        put_entry(&mut p, 0x0800, 0x0001);
        p.write(MAIN_SCREEN_ENABLE, 0x02);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
    }

    /// Returns the pixel at (0, 0) with BG3 and BG4 each drawn from one entry.
    fn bg34_pixel(bg3_entry: u16, bg4_entry: u16) -> u16 {
        let mut p = scene();
        set_colour(&mut p, 65, 0x001F); // BG3 block 64 + index 1
        set_colour(&mut p, 97, 0x03E0); // BG4 block 96 + index 1
        p.write(BG3SC, 0x08); // BG3 map at 0x1000
        p.write(BG4SC, 0x0C); // BG4 map at 0x1800
        put_entry(&mut p, 0x1000, bg3_entry);
        put_entry(&mut p, 0x1800, bg4_entry);
        p.write(MAIN_SCREEN_ENABLE, 0x0C);
        p.render_line(0);
        pixel(&p, 0, 0)
    }

    #[test]
    fn bg4_high_priority_beats_bg3_low_but_not_bg3_high() {
        assert_eq!(bg34_pixel(0x0001, 0x2001), 0x03E0); // BG4 high (38) over BG3 low (35)
        assert_eq!(bg34_pixel(0x2001, 0x2001), 0x001F); // BG3 high (39) over BG4 high (38)
    }

    /// Returns the pixel at (0, 0) with BG1 and BG3 both high priority.
    fn bg1_bg3_pixel(bgmode: u8) -> u16 {
        let mut p = scene();
        set_colour(&mut p, 1, 0x001F); // BG1 block 0 + index 1
        set_colour(&mut p, 65, 0x03E0); // BG3 block 64 + index 1
        p.write(BGMODE, bgmode);
        p.write(BG1SC, 0x00); // BG1 map at 0
        p.write(BG3SC, 0x08); // BG3 map at 0x1000
        put_entry(&mut p, 0x0000, 0x2001);
        put_entry(&mut p, 0x1000, 0x2001);
        p.write(MAIN_SCREEN_ENABLE, 0x05);
        p.render_line(0);
        pixel(&p, 0, 0)
    }

    #[test]
    fn bgmode_bit_3_does_not_move_bg3_in_mode_0() {
        assert_eq!(bg1_bg3_pixel(0x08), 0x001F);
        assert_eq!(bg1_bg3_pixel(0x00), 0x001F);
    }
}

#[cfg(test)]
mod mode34_render_tests {
    use super::*;

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    /// Writes a mode 7 register pair: the low byte first, then the high byte.
    fn set_pair(p: &mut Ppu, addr: u16, value: u16) {
        p.write(addr, value as u8);
        p.write(addr, (value >> 8) as u8);
    }

    fn pixel(p: &Ppu, x: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + 2 * x) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    /// Writes one tilemap entry as a little-endian VRAM word.
    fn put_entry(p: &mut Ppu, addr: usize, entry: u16) {
        let [low, high] = entry.to_le_bytes();
        p.vram.bytes_mut()[addr] = low;
        p.vram.bytes_mut()[addr + 1] = high;
    }

    /// Mode 3 at full brightness, backdrop black, BG1 map and characters at 0.
    /// Tile 1 is an 8bpp tile at VRAM 0x40 with colour index 7 on every pixel
    /// of all eight rows: planes 0-2 set, plane 3 clear.
    fn mode3_scene() -> Ppu {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(BGMODE, 0x03);
        p.write(BG1SC, 0x00);
        p.write(BG12NBA, 0x00);
        set_colour(&mut p, 0, 0x0000);
        for fy in 0..8 {
            let row = 0x40 + fy * 2;
            p.vram.bytes_mut()[row] = 0xFF; // planes 0 (low byte)
            p.vram.bytes_mut()[row + 1] = 0xFF; // plane 1 (high byte)
            p.vram.bytes_mut()[row + 16] = 0xFF; // plane 2 (low byte)
        }
        p
    }

    #[test]
    fn mode3_bg1_index_is_the_cgram_entry_and_palette_bits_are_ignored() {
        let mut p = mode3_scene();
        set_colour(&mut p, 7, 0x03E0);
        put_entry(&mut p, 0x0000, 0x0001 | (3 << 10));
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x03E0);
    }

    #[test]
    fn mode3_direct_colour_takes_its_palette_bits_from_the_entry() {
        let mut p = mode3_scene();
        p.write(colour::CGWSEL, 0x01); // direct colour on
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        put_entry(&mut p, 0x0000, 0x0001 | (6 << 10));
        p.render_line(0);
        // Index 7, palette 6: red 28, green 2 (palette bit 1), blue 4 (palette bit 2).
        assert_eq!(pixel(&p, 0, 0), 28 | (2 << 5) | (4 << 10));
        put_entry(&mut p, 0x0000, 0x0001);
        p.render_line(0);
        // Palette 0: red only.
        assert_eq!(pixel(&p, 0, 0), 28);
    }

    /// Mode 7 with an identity matrix, plane on the main screen, plane index 5
    /// at the origin (as in the mode 7 tests), and the given CGWSEL.
    fn mode7_scene(cgwsel: u8) -> Ppu {
        let mut p = Ppu::default();
        set_pair(&mut p, M7A, 0x0100);
        set_pair(&mut p, M7D, 0x0100);
        p.write(BGMODE, 0x07);
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        p.write(colour::CGWSEL, cgwsel);
        p.vram.bytes_mut()[17] = 5;
        p.write(INIDISP, 0x0F);
        p
    }

    #[test]
    fn mode7_plane_index_is_a_direct_colour_when_cgwsel_bit_0_is_set() {
        let mut direct_on = mode7_scene(0x01);
        direct_on.render_line(0);
        // Plane index 5 with palette 0: red 20.
        assert_eq!(pixel(&direct_on, 0, 0), 20);
        let mut direct_off = mode7_scene(0x00);
        set_colour(&mut direct_off, 5, 0x001F);
        direct_off.render_line(0);
        assert_eq!(pixel(&direct_off, 0, 0), 0x001F);
    }

    #[test]
    fn mode4_bg2_is_2bpp_with_cgram_block_zero() {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(BGMODE, 0x04);
        p.write(BG12NBA, 0x10); // BG2 characters at $2000
        p.write(BG2SC, 0x04); // BG2 map at $0800
        set_colour(&mut p, 1, 0x7C00);
        for fy in 0..8 {
            // Tile 1 (2bpp, 16 bytes) at $2010: plane 0 set on every row.
            p.vram.bytes_mut()[0x2010 + fy * 2] = 0xFF;
        }
        put_entry(&mut p, 0x0800, 0x0001);
        p.write(MAIN_SCREEN_ENABLE, 0x02);
        p.render_line(0);
        assert_eq!(pixel(&p, 0, 0), 0x7C00);
    }
}

#[cfg(test)]
mod brightness_rounding_tests {
    use super::scaled;

    #[test]
    fn scaled_rounds_each_channel_to_nearest() {
        // snes9x mul_brightness row 8, index 31: 0x11 (248 / 15 = 16.5, rounds up).
        assert_eq!(scaled(0x001F, 8), 17);
        // Row 8, index 1: 0x01 (8 / 15 = 0.53, rounds to 1).
        assert_eq!(scaled(0x0001, 8), 1);
        // Row 1, index 8: 0x01; index 7: 0x00.
        assert_eq!(scaled(0x0008, 1), 1);
        assert_eq!(scaled(0x0007, 1), 0);
        // Identity at full brightness.
        assert_eq!(scaled(0x7FFF, 15), 0x7FFF);
        // Green and blue channels use the same rounding.
        assert_eq!(scaled(0x0020, 8), 0x0020);
        assert_eq!(scaled(0x0400, 8), 0x0400);
    }
}

#[cfg(test)]
mod framebuffer_width_tests {
    use super::*;

    fn out_pixel(p: &Ppu, column: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + column) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    #[test]
    fn output_rows_hold_512_columns_of_bgr555() {
        let p = Ppu::default();
        assert_eq!(p.framebuffer().len(), FB_WIDTH * FB_HEIGHT * 2);
    }

    #[test]
    fn every_256_wide_pixel_fills_two_output_columns() {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(CGADD, 0);
        p.write(CGDATA, 0x1F);
        p.write(CGDATA, 0x00);
        p.render_line(0);
        for x in 0..LINE_WIDTH {
            assert_eq!(out_pixel(&p, 2 * x, 0), 0x001F, "column {}", 2 * x);
            assert_eq!(out_pixel(&p, 2 * x + 1, 0), 0x001F, "column {}", 2 * x + 1);
        }
    }
}

#[cfg(test)]
mod hires_render_tests {
    use super::*;

    fn set_colour(p: &mut Ppu, index: u8, colour: u16) {
        p.write(CGADD, index);
        p.write(CGDATA, colour as u8);
        p.write(CGDATA, (colour >> 8) as u8);
    }

    fn poke_words(p: &mut Ppu, byte_addr: usize, words: &[u16]) {
        for (i, word) in words.iter().enumerate() {
            let at = byte_addr + i * 2;
            p.vram.bytes_mut()[at..at + 2].copy_from_slice(&word.to_le_bytes());
        }
    }

    /// Output column `c` of row `y`, as a BGR555 word.
    fn column(p: &Ppu, c: usize, y: usize) -> u16 {
        let i = (y * FB_WIDTH + c) * 2;
        u16::from(p.fb[i]) | (u16::from(p.fb[i + 1]) << 8)
    }

    /// Tile 1 of BG1 at $2020 (4bpp), colour index 1 on every pixel.
    fn bg1_solid_tile(p: &mut Ppu) {
        let mut words = [0u16; 16];
        for word in &mut words[..8] {
            *word = 0x00FF;
        }
        poke_words(p, 0x2000 + 32, &words);
    }

    /// Hi-res scene at full brightness: backdrop 0x7C00, BG1 colour 1 = 0x001F.
    fn hires_scene(bgmode: u8) -> Ppu {
        let mut p = Ppu::default();
        p.write(INIDISP, 0x0F);
        p.write(BGMODE, bgmode);
        p.write(BG12NBA, 0x01); // BG1 characters at $2000
        set_colour(&mut p, 0, 0x7C00);
        set_colour(&mut p, 1, 0x001F);
        bg1_solid_tile(&mut p);
        p
    }

    #[test]
    fn hires_even_columns_show_the_backdrop_without_subscreen_layers() {
        let mut p = hires_scene(0x05);
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        poke_words(&mut p, 0x0000, &[0x0001]); // entry 0: tile 1
        p.render_line(0);
        // Odd columns carry the main pixels; even columns carry the subscreen,
        // which is the backdrop when TS is clear.
        assert_eq!(column(&p, 0, 0), 0x7C00); // edge: subscreen pixel 0
        assert_eq!(column(&p, 1, 0), 0x001F); // main 0
        assert_eq!(column(&p, 2, 0), 0x7C00); // subscreen 1
        assert_eq!(column(&p, 15, 0), 0x001F); // main 7
        assert_eq!(column(&p, 16, 0), 0x7C00); // subscreen 8
        assert_eq!(column(&p, 17, 0), 0x7C00); // main 8 is transparent
    }

    #[test]
    fn hires_even_columns_show_the_subscreen_layer() {
        let mut p = hires_scene(0x05);
        p.write(MAIN_SCREEN_ENABLE, 0x00);
        p.write(SUB_SCREEN_ENABLE, 0x01); // BG1 on the subscreen
        p.write(colour::CGWSEL, 0x02); // subscreen layers on
        poke_words(&mut p, 0x0000, &[0x0001]);
        p.render_line(0);
        assert_eq!(column(&p, 1, 0), 0x7C00); // main: backdrop
        assert_eq!(column(&p, 0, 0), 0x001F); // edge: subscreen pixel 0
        assert_eq!(column(&p, 2, 0), 0x001F); // subscreen pixel 1
        assert_eq!(column(&p, 14, 0), 0x001F); // subscreen pixel 7
        assert_eq!(column(&p, 16, 0), 0x7C00); // subscreen pixel 8 is transparent
    }

    #[test]
    fn hires_last_column_is_main_pixel_255_alone() {
        let mut p = hires_scene(0x05);
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        // Thirty-two tile-1 entries cover all 256 logical pixels.
        poke_words(&mut p, 0x0000, &[0x0001; 32]);
        p.render_line(0);
        assert_eq!(column(&p, 511, 0), 0x001F); // main 255
        assert_eq!(column(&p, 510, 0), 0x7C00); // subscreen 255 (backdrop)
        assert_eq!(column(&p, 509, 0), 0x001F); // main 254
    }

    #[test]
    fn hires_tiles_are_eight_pixels_wide_even_with_16_pixel_tiles() {
        let mut p = hires_scene(0x15); // mode 5, BG1 uses 16-pixel tiles
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        // Entries 0 and 1 are tile 1. At 8 pixels wide, main 8 reads entry 1.
        // At 16 pixels wide it would read sub-tile 2, which is empty.
        poke_words(&mut p, 0x0000, &[0x0001, 0x0001]);
        p.render_line(0);
        assert_eq!(column(&p, 15, 0), 0x001F); // main 7
        assert_eq!(column(&p, 17, 0), 0x001F); // main 8
    }

    #[test]
    fn hires_odd_columns_math_the_main_pixel_with_the_subscreen_pixel_at_its_index() {
        let mut p = hires_scene(0x05);
        set_colour(&mut p, 1, 0x0005); // BG1 index 1
        set_colour(&mut p, 2, 0x0003); // BG2 index 2
        p.write(BG12NBA, 0x31); // BG1 at $2000, BG2 at $6000
        p.write(BG2SC, 0x04); // BG2 map at $0800
                              // BG2 tile 1 (2bpp, 16 bytes at $6010): index 2 on every pixel.
        poke_words(&mut p, 0x6010, &[0xFF00; 8]);
        poke_words(&mut p, 0x0000, &[0x0001]);
        poke_words(&mut p, 0x0800, &[0x0001]);
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        p.write(SUB_SCREEN_ENABLE, 0x02); // BG2 on the subscreen
        p.write(colour::CGWSEL, 0x02); // subscreen layers on, math always
        p.write(colour::CGADSUB, 0x81); // subtract on BG1
        p.render_line(0);
        assert_eq!(column(&p, 1, 0), 0x0002); // main 0 (5) - subscreen 0 (3)
        assert_eq!(column(&p, 3, 0), 0x0002); // main 1 - subscreen 1
    }

    #[test]
    fn mode6_has_no_bg2() {
        let mut p = hires_scene(0x06);
        p.write(BG2SC, 0x04);
        p.write(BG3SC, 0x08);
        set_colour(&mut p, 2, 0x03E0);
        // BG2 tile 1 (2bpp) at $0010 would be green if BG2 were drawn.
        poke_words(&mut p, 0x0010, &[0xFF00; 8]);
        poke_words(&mut p, 0x0800, &[0x0001]);
        p.write(MAIN_SCREEN_ENABLE, 0x02);
        p.render_line(0);
        assert_eq!(column(&p, 1, 0), 0x7C00);
    }

    #[test]
    fn mode6_draws_bg1_in_hires_columns() {
        let mut p = hires_scene(0x06);
        p.write(BG3SC, 0x08); // offset table map at $1000, all zero
        p.write(MAIN_SCREEN_ENABLE, 0x01);
        poke_words(&mut p, 0x0000, &[0x0001]);
        p.render_line(0);
        assert_eq!(column(&p, 1, 0), 0x001F);
        assert_eq!(column(&p, 3, 0), 0x001F);
    }
}
