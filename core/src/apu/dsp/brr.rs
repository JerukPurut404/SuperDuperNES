//! BRR decoding: 9-byte blocks of sixteen 4-bit samples, as the S-DSP plays them.
//!
//! Block layout, from Anomie's S-DSP documentation (BRR DECODING):
//!
//!   byte 0   ssss ffle   s = shift (bits 7-4), f = filter (bits 3-2),
//!                        l = bit 1, e = bit 0
//!   bytes 1-8            sixteen 4-bit samples, high nibble first
//!
//! Verified against the documentation text: header bits, filters 1-3,
//! shifts 13-15, and the 16-bit clamp.
//! ASSUMPTION: the 15-bit clip in `clip15` (the text says "clipped to 15 bits"
//! and defines clip as bit truncation; the sign-preserving form is adopted).
//! ASSUMPTION: `>>` on negative values rounds toward negative infinity.

/// Bytes in one BRR block.
pub const BLOCK_BYTES: usize = 9;
/// Samples decoded from one block.
pub const SAMPLES_PER_BLOCK: usize = 16;

/// The two previous 15-bit output samples of one voice, S(x-1) and S(x-2).
/// Kept across blocks and loops. KON does not clear it; see the voice code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub y1: i32,
    pub y2: i32,
}

/// The parsed header byte of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Shift, 0-15.
    pub shift: u8,
    /// Filter, 0-3.
    pub filter: u8,
    /// Bit 1 (`l`). Only matters when `end_flag` is set: set means the voice
    /// continues at the loop address, clear means Release.
    pub loop_flag: bool,
    /// Bit 0 (`e`). Sets ENDX when the block completes; the next block is the
    /// loop address.
    pub end_flag: bool,
}

impl Header {
    pub fn parse(byte: u8) -> Header {
        Header {
            shift: byte >> 4,
            filter: (byte >> 2) & 0x03,
            loop_flag: (byte & 0x02) != 0,
            end_flag: (byte & 0x01) != 0,
        }
    }
}

/// The signed 4-bit value of a nibble, -8..=7.
pub fn sign_nibble(nibble: u8) -> i32 {
    let v = i32::from(nibble & 0x0F);
    if v >= 8 {
        v - 16
    } else {
        v
    }
}

/// First stage: the signed nibble, shifted and halved.
///
/// Shifts 0-12: `RD = (D << shift) >> 1`.
/// Shifts 13-15: RD is 0 for a non-negative nibble and -2048 (0xF800) for a
/// negative one. These are the values shift 12 gives for nibbles 0 and F.
pub fn unfiltered(nibble: u8, shift: u8) -> i32 {
    let d = sign_nibble(nibble);
    if shift >= 13 {
        if d < 0 {
            -2048
        } else {
            0
        }
    } else {
        (d << shift) >> 1
    }
}

/// Second stage: RD plus the filter terms, computed wide. `p` is RD.
pub fn apply_filter(filter: u8, p: i32, y1: i32, y2: i32) -> i32 {
    match filter {
        0 => p,
        1 => p + y1 + ((-y1) >> 4),
        2 => p + (y1 << 1) + ((-((y1 << 1) + y1)) >> 5) - y2 + (y2 >> 4),
        // The filter field is two bits, so the remaining value is 3.
        _ => p + (y1 << 1) + ((-(y1 + (y1 << 2) + (y1 << 3))) >> 6) - y2 + (((y2 << 1) + y2) >> 4),
    }
}

/// The filter sum is clamped to 16 bits at the end ("clamped to 16 bits at the end").
pub fn clamp16(v: i32) -> i32 {
    v.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

/// Then clipped to 15 bits. ASSUMPTION: sign-preserving form.
pub fn clip15(v: i32) -> i32 {
    ((v & 0x7FFF) ^ 0x4000) - 0x4000
}

/// Decodes one block into 16 samples, updating `history` as it goes.
pub fn decode_block(block: &[u8; BLOCK_BYTES], history: &mut History) -> [i16; SAMPLES_PER_BLOCK] {
    let header = Header::parse(block[0]);
    let mut out = [0i16; SAMPLES_PER_BLOCK];
    for (i, sample) in out.iter_mut().enumerate() {
        let byte = block[1 + i / 2];
        let nibble = if (i & 1) == 0 { byte >> 4 } else { byte & 0x0F };
        let rd = unfiltered(nibble, header.shift);
        let filtered = apply_filter(header.filter, rd, history.y1, history.y2);
        let s = clip15(clamp16(filtered));
        *sample = s as i16;
        history.y2 = history.y1;
        history.y1 = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_reads_shift_and_filter() {
        let h = Header::parse(0xB4);
        assert_eq!(h.shift, 11);
        assert_eq!(h.filter, 1);
        assert!(!h.loop_flag);
        assert!(!h.end_flag);
    }

    #[test]
    fn header_end_and_loop_bits_are_separate() {
        let end_only = Header::parse(0x01);
        assert!(end_only.end_flag && !end_only.loop_flag);
        let loop_only = Header::parse(0x02);
        assert!(!loop_only.end_flag && loop_only.loop_flag);
        let both = Header::parse(0x03);
        assert!(both.end_flag && both.loop_flag);
    }

    #[test]
    fn sign_nibble_covers_minus_eight_to_seven() {
        assert_eq!(sign_nibble(0x0), 0);
        assert_eq!(sign_nibble(0x7), 7);
        assert_eq!(sign_nibble(0x8), -8);
        assert_eq!(sign_nibble(0xF), -1);
    }

    #[test]
    fn unfiltered_shifts_then_halves() {
        assert_eq!(unfiltered(0x1, 0), 0);
        assert_eq!(unfiltered(0x2, 0), 1);
        assert_eq!(unfiltered(0xE, 4), -16);
    }

    #[test]
    fn shifts_13_to_15_force_zero_or_minus_2048() {
        assert_eq!(unfiltered(0x1, 13), 0);
        assert_eq!(unfiltered(0x7, 15), 0);
        assert_eq!(unfiltered(0x0, 15), 0);
        assert_eq!(unfiltered(0xF, 13), -2048);
        assert_eq!(unfiltered(0x8, 14), -2048);
    }

    #[test]
    fn shift_12_is_the_normal_formula() {
        assert_eq!(unfiltered(0xF, 12), -2048);
        assert_eq!(unfiltered(0x1, 12), 2048);
    }

    #[test]
    fn filter_zero_passes_the_sample_through() {
        assert_eq!(apply_filter(0, 123, 999, -5), 123);
    }

    #[test]
    fn filter_one_uses_fifteen_sixteenths_of_the_previous_output() {
        assert_eq!(apply_filter(1, 0, 16, 0), 15);
        assert_eq!(apply_filter(1, 0, -16, 0), -15);
    }

    #[test]
    fn filters_two_and_three_match_their_fractions() {
        assert_eq!(apply_filter(2, 0, 32, 0), 61);
        assert_eq!(apply_filter(2, 0, 0, 16), -15);
        assert_eq!(apply_filter(3, 0, 64, 0), 115);
        assert_eq!(apply_filter(3, 0, 0, 16), -13);
    }

    #[test]
    fn decode_block_takes_the_high_nibble_first() {
        let block = [0x40, 0x12, 0, 0, 0, 0, 0, 0, 0];
        let mut history = History::default();
        let out = decode_block(&block, &mut history);
        assert_eq!(out[0], 8);
        assert_eq!(out[1], 16);
        assert_eq!(out[2], 0);
    }

    #[test]
    fn decode_block_carries_history_into_the_next_block() {
        // Block 1: shift 0, filter 0. Sample 14 = nibble 7 -> 3, sample 15 = nibble 3 -> 1.
        let block1 = [0x00, 0, 0, 0, 0, 0, 0, 0, 0x73];
        let mut history = History::default();
        let out1 = decode_block(&block1, &mut history);
        assert_eq!(out1[14], 3);
        assert_eq!(out1[15], 1);
        assert_eq!(history, History { y1: 1, y2: 3 });

        // Block 2: shift 0, filter 2. First nibble 0, so RD = 0 and
        // out = 2*1 + ((-3) >> 5) - 3 + (3 >> 4) = 2 - 1 - 3 + 0 = -2.
        let block2 = [0x08, 0, 0, 0, 0, 0, 0, 0, 0];
        let out2 = decode_block(&block2, &mut history);
        assert_eq!(out2[0], -2);
    }

    #[test]
    fn clamp16_limits_to_the_sixteen_bit_range() {
        assert_eq!(clamp16(40_000), 32_767);
        assert_eq!(clamp16(-40_000), -32_768);
        assert_eq!(clamp16(5), 5);
    }

    #[test]
    fn clip15_wraps_to_fifteen_signed_bits() {
        assert_eq!(clip15(16_383), 16_383);
        assert_eq!(clip15(16_384), -16_384);
        assert_eq!(clip15(-16_385), 16_383);
        assert_eq!(clip15(-1), -1);
    }
}
