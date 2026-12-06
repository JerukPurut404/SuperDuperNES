//! Colour math and the math window (milestone 7f).
//!
//! Pure functions over BGR555 words and register bytes. `render.rs` decides
//! which pixels reach them. Only the math window is modelled. The BG/OBJ
//! window masks (W12SEL, W34SEL, WOBJSEL bits 3-0, TMW, TSW) are not.
//!
//! Window selector bits (WOBJSEL, W12SEL, W34SEL): bit 1 enables the window
//! and bit 0 inverts it. So 0 and 1 disable it, 2 is inside, 3 is outside.
//! ASSUMPTION: this bit layout comes from the register documentation as
//! corrected by the user. A second source is still open.
//! ASSUMPTION: when CGWSEL bit 1 is clear, the fixed colour counts as an
//! opaque subscreen pixel and may be halved. When bit 1 is set and no
//! subscreen layer is opaque, it is not halved. Both rules follow the
//! reference's half-colour note.
//! ASSUMPTION: colour math is applied after the layers are combined and
//! before brightness.

pub const CGWSEL: u16 = 0x2130;
pub const CGADSUB: u16 = 0x2131;
pub const WOBJSEL: u16 = 0x2125;
pub const WH0: u16 = 0x2126;
pub const WH1: u16 = 0x2127;
pub const WH2: u16 = 0x2128;
pub const WH3: u16 = 0x2129;
pub const WOBJLOG: u16 = 0x212B;

/// CGWSEL bit 1: the subscreen shows BG layers. Clear: backdrop only.
const SUB_LAYERS_ON: u8 = 0x02;
/// CGADSUB bit 5: math applies to a backdrop main-screen pixel.
const BACKDROP_MATH: u8 = 0x20;
/// CGADSUB bit 6: halve the result.
const HALF: u8 = 0x40;
/// CGADSUB bit 7: subtract instead of add.
pub const SUBTRACT: u8 = 0x80;

/// Whether the subscreen shows BG layers (CGWSEL bit 1).
pub fn subscreen_layers_on(cgwsel: u8) -> bool {
    (cgwsel & SUB_LAYERS_ON) != 0
}

/// Whether math applies to a main-screen pixel. `layer` is None for the backdrop.
pub fn math_enabled_for(cgadsub: u8, layer: Option<usize>) -> bool {
    match layer {
        Some(index) => ((cgadsub >> index) & 1) != 0,
        None => (cgadsub & BACKDROP_MATH) != 0,
    }
}

/// Whether the result is halved. Ignored when the main screen is forced black,
/// and when the subscreen is transparent while subscreen layers are on.
pub fn half_applies(
    cgadsub: u8,
    subscreen_layers: bool,
    subscreen_pixel: bool,
    forced_black: bool,
) -> bool {
    (cgadsub & HALF) != 0 && !forced_black && (subscreen_pixel || !subscreen_layers)
}

/// One window area: None when disabled, otherwise whether x is inside the
/// area. `mode` is the 2-bit selector: bit 1 enables, bit 0 inverts.
fn area(x: usize, left: u8, right: u8, mode: u8) -> Option<bool> {
    let inside = (usize::from(left)..=usize::from(right)).contains(&x);
    match mode & 0x03 {
        2 => Some(inside),
        3 => Some(!inside),
        _ => None,
    }
}

/// Whether x is inside the math window. Window 1 uses WOBJSEL bits 5-4 and
/// window 2 uses bits 7-6. When both are enabled, WOBJLOG bits 3-2 combine
/// them (0 OR, 1 AND, 2 XOR, 3 XNOR). When neither is enabled, the window is
/// empty.
pub fn in_math_window(x: usize, wh: [u8; 4], wobjsel: u8, wobjlog: u8) -> bool {
    let first = area(x, wh[0], wh[1], wobjsel >> 4);
    let second = area(x, wh[2], wh[3], wobjsel >> 6);
    match (first, second) {
        (None, None) => false,
        (Some(a), None) | (None, Some(a)) => a,
        (Some(a), Some(b)) => match (wobjlog >> 2) & 0x03 {
            0 => a || b,
            1 => a && b,
            2 => a != b,
            _ => a == b,
        },
    }
}

/// CGWSEL bits 5-4: whether math may apply at this pixel.
pub fn math_allowed(cgwsel: u8, in_window: bool) -> bool {
    match (cgwsel >> 4) & 0x03 {
        0 => true,
        1 => in_window,
        2 => !in_window,
        _ => false,
    }
}

/// CGWSEL bits 7-6: whether the main screen is forced black at this pixel.
pub fn force_black(cgwsel: u8, in_window: bool) -> bool {
    match cgwsel >> 6 {
        3 => true,
        2 => in_window,
        1 => !in_window,
        _ => false,
    }
}

/// COLDATA: a write changes only the channels its bits select (7 blue,
/// 6 green, 5 red) to its 5-bit intensity.
pub fn apply_coldata(fixed: u16, value: u8) -> u16 {
    let intensity = u16::from(value & 0x1F);
    let mut out = fixed;
    if (value & 0x80) != 0 {
        out = (out & !(0x1Fu16 << 10)) | (intensity << 10);
    }
    if (value & 0x40) != 0 {
        out = (out & !(0x1Fu16 << 5)) | (intensity << 5);
    }
    if (value & 0x20) != 0 {
        out = (out & !0x1Fu16) | intensity;
    }
    out
}

fn channels(word: u16) -> [i32; 3] {
    [
        i32::from(word & 0x1F),
        i32::from((word >> 5) & 0x1F),
        i32::from((word >> 10) & 0x1F),
    ]
}

fn pack(out: [i32; 3]) -> u16 {
    (out[0] as u16) | ((out[1] as u16) << 5) | ((out[2] as u16) << 10)
}

/// Adds or subtracts two BGR555 colours per channel. Halving happens before
/// saturation, so a negative difference halved still saturates to 0.
pub fn combine(main: u16, sub: u16, subtract: bool, half: bool) -> u16 {
    let m = channels(main);
    let s = channels(sub);
    let out: [i32; 3] = std::array::from_fn(|i| {
        let sum = if subtract { m[i] - s[i] } else { m[i] + s[i] };
        let shifted = if half { sum >> 1 } else { sum };
        shifted.clamp(0, 31)
    });
    pack(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coldata_writes_only_the_selected_channels() {
        let red_5 = apply_coldata(0, 0x20 | 0x05);
        assert_eq!(red_5, 0x0005);
        let blue_10 = apply_coldata(red_5, 0x80 | 0x0A);
        assert_eq!(blue_10, 0x0005 | (0x000A << 10));
        // A write with no channel bits changes nothing.
        assert_eq!(apply_coldata(blue_10, 0x1F), blue_10);
    }

    #[test]
    fn add_and_subtract_saturate_each_channel() {
        let red_31 = 0x001F;
        let red_5 = 0x0005;
        assert_eq!(combine(red_31, red_31, false, false), red_31);
        assert_eq!(combine(red_31, red_5, true, false), 0x001A);
        assert_eq!(combine(red_5, red_31, true, false), 0);
    }

    #[test]
    fn half_divides_the_sum() {
        assert_eq!(combine(0x000A, 0x0006, false, true), 0x0008);
        assert_eq!(combine(0x001F, 0x001F, false, true), 0x001F);
    }

    #[test]
    fn math_window_area_follows_the_selector_bits() {
        // WH0 62, WH1 194. Bits 5-4 = 10 is inside, 11 is outside, and
        // 0x or 01 disables the window.
        let wh = [62, 194, 0, 0];
        // $23: window 1 inside, so math applies between the edges.
        assert!(in_math_window(100, wh, 0x23, 0));
        assert!(!in_math_window(10, wh, 0x23, 0));
        assert!(!in_math_window(200, wh, 0x23, 0));
        // $33: window 1 outside, the opposite.
        assert!(in_math_window(10, wh, 0x33, 0));
        assert!(!in_math_window(100, wh, 0x33, 0));
        // $13: enable bit clear, so the window is disabled and the area empty.
        assert!(!in_math_window(100, wh, 0x13, 0));
        // $00: both windows disabled.
        assert!(!in_math_window(100, wh, 0x00, 0));
    }

    #[test]
    fn two_windows_combine_with_wobjlog() {
        // Window 1 inside [0, 100], window 2 inside [50, 150].
        // $A0: both windows inside.
        let wh = [0, 100, 50, 150];
        let at_25 = |logic| in_math_window(25, wh, 0xA0, logic);
        assert!(at_25(0x00)); // OR
        assert!(!at_25(0x04)); // AND
        assert!(at_25(0x08)); // XOR
        assert!(!at_25(0x0C)); // XNOR
        let at_75 = |logic| in_math_window(75, wh, 0xA0, logic);
        assert!(at_75(0x00));
        assert!(at_75(0x04));
        assert!(!at_75(0x08));
        assert!(at_75(0x0C));
    }

    #[test]
    fn math_allowed_follows_cgwsel_bits_5_and_4() {
        // $12: math only inside the math window.
        assert!(math_allowed(0x12, true));
        assert!(!math_allowed(0x12, false));
        // Bits 5-4 = 2: outside only. Bits 5-4 = 3: never. 0: always.
        assert!(math_allowed(0x20, false));
        assert!(!math_allowed(0x30, true));
        assert!(math_allowed(0x00, false));
    }

    #[test]
    fn force_black_follows_cgwsel_bits_7_and_6() {
        assert!(!force_black(0x12, true));
        assert!(force_black(0xC0, false)); // 3: always
        assert!(force_black(0x80, true)); // 2: inside the math window
        assert!(force_black(0x40, false)); // 1: outside the math window
        assert!(!force_black(0x40, true));
        assert!(!force_black(0x00, true));
    }

    #[test]
    fn half_is_ignored_on_transparent_subscreen_only_when_layers_are_on() {
        // Subscreen layers off: the fixed colour may be halved.
        assert!(half_applies(0x40, false, false, false));
        // Subscreen layers on but transparent: not halved.
        assert!(!half_applies(0x40, true, false, false));
        // Opaque subscreen pixel: halved.
        assert!(half_applies(0x40, true, true, false));
        // Forced black: never halved.
        assert!(!half_applies(0x40, true, true, true));
        // Half bit clear.
        assert!(!half_applies(0x00, false, true, false));
    }

    #[test]
    fn math_enabled_for_reads_cgadsub_bits() {
        assert!(math_enabled_for(0x21, Some(0)));
        assert!(!math_enabled_for(0x21, Some(1)));
        assert!(math_enabled_for(0x20, None));
        assert!(!math_enabled_for(0x01, None));
    }
}
