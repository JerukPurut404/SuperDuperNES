//! ADC and SBC for the 65C816: binary and decimal, 8-bit and 16-bit.
//!
//! The width comes from the accumulator rule (8-bit when E or M is set).
//! Decimal mode comes from D. These functions read and write Registers only.
//! They never touch the bus, so the opcode layer must fetch the operand first.
//!
//! Decimal arithmetic works one BCD digit at a time, passing a carry (ADC) or
//! borrow (SBC) to the next digit. For valid BCD operands this gives the
//! decimal answer. Digits A-F are not defined here.

use crate::cpu::registers::Registers;

/// ADC: A = A + operand + C. Sets C, V, N, Z.
pub fn adc(regs: &mut Registers, operand: u16) {
    let wide = !regs.acc_is_8bit();
    let a = accumulator(regs, wide);
    let m = u32::from(operand) & mask(wide);
    let carry_in = regs.flag_c;

    let (result, carry) = if regs.flag_d {
        decimal_add(a, m, carry_in, digits(wide))
    } else {
        binary_add(a, m, carry_in, wide)
    };
    let overflow = signed_overflow(a, m, result, wide);
    store_accumulator(regs, result, wide, carry, overflow);
}

/// SBC: A = A - operand - (1 - C). Sets C, V, N, Z.
pub fn sbc(regs: &mut Registers, operand: u16) {
    let wide = !regs.acc_is_8bit();
    let a = accumulator(regs, wide);
    let m = u32::from(operand) & mask(wide);
    let carry_in = regs.flag_c;

    // A - M - borrow equals A + (not M) + carry. The overflow flag always comes
    // from this binary form, even in decimal mode.
    let not_m = !m & mask(wide);
    let (binary, binary_carry) = binary_add(a, not_m, carry_in, wide);
    let overflow = signed_overflow(a, not_m, binary, wide);

    let (result, carry) = if regs.flag_d {
        decimal_sub(a, m, carry_in, digits(wide))
    } else {
        (binary, binary_carry)
    };
    store_accumulator(regs, result, wide, carry, overflow);
}

fn mask(wide: bool) -> u32 {
    if wide {
        0xFFFF
    } else {
        0x00FF
    }
}

fn sign_bit(wide: bool) -> u32 {
    if wide {
        0x8000
    } else {
        0x0080
    }
}

fn digits(wide: bool) -> u32 {
    if wide {
        4
    } else {
        2
    }
}

/// The accumulator as a u32. Only the low byte counts in 8-bit mode.
fn accumulator(regs: &Registers, wide: bool) -> u32 {
    if wide {
        u32::from(regs.c)
    } else {
        u32::from(regs.a())
    }
}

/// Plain binary addition with carry in, masked to the width.
fn binary_add(a: u32, b: u32, carry_in: bool, wide: bool) -> (u32, bool) {
    let sum = a + b + u32::from(carry_in);
    (sum & mask(wide), sum > mask(wide))
}

/// Signed overflow: both inputs share a sign and the result's sign differs.
/// Works for addition, and for subtraction when b is the inverted operand.
fn signed_overflow(a: u32, b: u32, result: u32, wide: bool) -> bool {
    (!(a ^ b) & (a ^ result) & sign_bit(wide)) != 0
}

/// Decimal addition, one digit at a time. Returns the digits and the carry out.
fn decimal_add(a: u32, b: u32, carry_in: bool, digit_count: u32) -> (u32, bool) {
    let mut carry = u32::from(carry_in);
    let mut result = 0;
    for i in 0..digit_count {
        let shift = 4 * i;
        let mut digit = ((a >> shift) & 0xF) + ((b >> shift) & 0xF) + carry;
        carry = 0;
        if digit >= 10 {
            digit -= 10;
            carry = 1;
        }
        result |= digit << shift;
    }
    (result, carry == 1)
}

/// Decimal subtraction, one digit at a time. Returns the digits and the carry
/// flag, which is set when there was no borrow out of the top digit.
fn decimal_sub(a: u32, b: u32, carry_in: bool, digit_count: u32) -> (u32, bool) {
    let mut borrow = i32::from(!carry_in);
    let mut result = 0;
    for i in 0..digit_count {
        let shift = 4 * i;
        let da = ((a >> shift) & 0xF) as i32;
        let db = ((b >> shift) & 0xF) as i32;
        let mut digit = da - db - borrow;
        borrow = 0;
        if digit < 0 {
            digit += 10;
            borrow = 1;
        }
        result |= (digit as u32) << shift;
    }
    (result, borrow == 0)
}

/// Writes the result back and sets N and Z from it. The `as` casts are safe
/// here: the result was already masked to the width.
fn store_accumulator(regs: &mut Registers, result: u32, wide: bool, carry: bool, overflow: bool) {
    if wide {
        regs.c = result as u16;
        regs.set_nz16(result as u16);
    } else {
        regs.set_a8(result as u8);
        regs.set_nz8(result as u8);
    }
    regs.flag_c = carry;
    regs.flag_v = overflow;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Native mode with the given width, decimal flag, and carry.
    fn native(wide: bool, decimal: bool, carry: bool) -> Registers {
        let mut r = Registers::power_on();
        r.flag_e = false;
        r.flag_m = !wide;
        r.flag_d = decimal;
        r.flag_c = carry;
        r
    }

    /// BCD encoding of a plain decimal number: 42 -> 0x42, 1234 -> 0x1234.
    fn to_bcd(mut n: u32) -> u32 {
        let mut out = 0;
        let mut shift = 0;
        while n > 0 {
            out |= (n % 10) << shift;
            n /= 10;
            shift += 4;
        }
        out
    }

    // ---- Binary ----

    #[test]
    fn binary_adc_8bit_sets_overflow_and_negative() {
        let mut r = native(false, false, false);
        r.c = 0x50;
        adc(&mut r, 0x50);
        assert_eq!(r.c, 0xA0);
        assert!(r.flag_v);
        assert!(r.flag_n);
        assert!(!r.flag_c);
        assert!(!r.flag_z);
    }

    #[test]
    fn binary_adc_8bit_carry_and_zero() {
        let mut r = native(false, false, false);
        r.c = 0xFF;
        adc(&mut r, 0x01);
        assert_eq!(r.c, 0x00);
        assert!(r.flag_c);
        assert!(r.flag_z);
        assert!(!r.flag_v);
    }

    #[test]
    fn binary_adc_16bit_signed_overflow() {
        let mut r = native(true, false, false);
        r.c = 0x7FFF;
        adc(&mut r, 0x0001);
        assert_eq!(r.c, 0x8000);
        assert!(r.flag_v);
        assert!(r.flag_n);
    }

    #[test]
    fn binary_adc_16bit_carry_and_zero() {
        let mut r = native(true, false, false);
        r.c = 0xFFFF;
        adc(&mut r, 0x0001);
        assert_eq!(r.c, 0x0000);
        assert!(r.flag_c);
        assert!(r.flag_z);
    }

    #[test]
    fn adc_8bit_keeps_the_b_byte() {
        let mut r = native(false, false, false);
        r.c = 0xBE10;
        adc(&mut r, 0x01);
        assert_eq!(r.c, 0xBE11);
    }

    #[test]
    fn binary_sbc_8bit_borrow_and_overflow() {
        // 0x50 - 0xB0 borrows, and 80 - (-80) overflows signed range.
        let mut r = native(false, false, true);
        r.c = 0x50;
        sbc(&mut r, 0xB0);
        assert_eq!(r.c, 0xA0);
        assert!(!r.flag_c);
        assert!(r.flag_v);
        assert!(r.flag_n);
    }

    #[test]
    fn binary_sbc_with_borrow_in() {
        // Carry clear means one extra borrow: 0 - 0 - 1 = $FF.
        let mut r = native(false, false, false);
        r.c = 0x00;
        sbc(&mut r, 0x00);
        assert_eq!(r.c, 0x00FF);
        assert!(!r.flag_c);
    }

    #[test]
    fn binary_sbc_16bit_borrow() {
        let mut r = native(true, false, true);
        r.c = 0x0000;
        sbc(&mut r, 0x0001);
        assert_eq!(r.c, 0xFFFF);
        assert!(!r.flag_c);
        assert!(r.flag_n);
    }

    // ---- Decimal: hand-checked spot values ----

    #[test]
    fn decimal_adc_spot_checks() {
        // 15 + 27 = 42
        let mut r = native(false, true, false);
        r.c = 0x15;
        adc(&mut r, 0x27);
        assert_eq!(r.c, 0x42);
        assert!(!r.flag_c);

        // 99 + 01 = 00 with carry out
        let mut r = native(false, true, false);
        r.c = 0x99;
        adc(&mut r, 0x01);
        assert_eq!(r.c, 0x00);
        assert!(r.flag_c);
        assert!(r.flag_z);

        // 58 + 46 + carry-in 1 = 105
        let mut r = native(false, true, true);
        r.c = 0x58;
        adc(&mut r, 0x46);
        assert_eq!(r.c, 0x05);
        assert!(r.flag_c);
    }

    #[test]
    fn decimal_sbc_spot_checks() {
        // 46 - 12 with no borrow = 34
        let mut r = native(false, true, true);
        r.c = 0x46;
        sbc(&mut r, 0x12);
        assert_eq!(r.c, 0x34);
        assert!(r.flag_c);

        // 12 - 13 = -1, which is 99 with a borrow
        let mut r = native(false, true, true);
        r.c = 0x12;
        sbc(&mut r, 0x13);
        assert_eq!(r.c, 0x99);
        assert!(!r.flag_c);

        // 00 - 01 with the borrow pending = 98 with a borrow
        let mut r = native(false, true, false);
        r.c = 0x00;
        sbc(&mut r, 0x01);
        assert_eq!(r.c, 0x98);
        assert!(!r.flag_c);
    }

    #[test]
    fn decimal_16bit_spot_checks() {
        let mut r = native(true, true, false);
        r.c = 0x9999;
        adc(&mut r, 0x0001);
        assert_eq!(r.c, 0x0000);
        assert!(r.flag_c);

        let mut r = native(true, true, false);
        r.c = 0x1234;
        adc(&mut r, 0x4321);
        assert_eq!(r.c, 0x5555);
        assert!(!r.flag_c);

        let mut r = native(true, true, true);
        r.c = 0x1000;
        sbc(&mut r, 0x0001);
        assert_eq!(r.c, 0x0999);
        assert!(r.flag_c);
    }

    // ---- Decimal: exhaustive against integer arithmetic ----

    #[test]
    fn decimal_adc_8bit_matches_decimal_arithmetic_for_all_valid_inputs() {
        for a in 0..100u32 {
            for b in 0..100u32 {
                for c in [false, true] {
                    let mut r = native(false, true, c);
                    r.c = to_bcd(a) as u16;
                    adc(&mut r, to_bcd(b) as u16);

                    let sum = a + b + u32::from(c);
                    assert_eq!(
                        u32::from(r.a()),
                        to_bcd(sum % 100),
                        "ADC {a} + {b} carry={c}"
                    );
                    assert_eq!(r.flag_c, sum >= 100, "ADC carry {a} + {b} carry={c}");
                }
            }
        }
    }

    #[test]
    fn decimal_sbc_8bit_matches_decimal_arithmetic_for_all_valid_inputs() {
        for a in 0..100u32 {
            for b in 0..100u32 {
                for c in [false, true] {
                    let mut r = native(false, true, c);
                    r.c = to_bcd(a) as u16;
                    sbc(&mut r, to_bcd(b) as u16);

                    let raw = a as i32 - b as i32 - i32::from(!c);
                    let (expected, no_borrow) = if raw < 0 {
                        (raw + 100, false)
                    } else {
                        (raw, true)
                    };
                    assert_eq!(
                        u32::from(r.a()),
                        to_bcd(expected as u32),
                        "SBC {a} - {b} carry={c}"
                    );
                    assert_eq!(r.flag_c, no_borrow, "SBC borrow {a} - {b} carry={c}");
                }
            }
        }
    }

    #[test]
    fn decimal_16bit_edge_cases_match_decimal_arithmetic() {
        let edges = [0u32, 1, 9, 10, 99, 100, 999, 1000, 4321, 5000, 9998, 9999];
        for &a in &edges {
            for &b in &edges {
                for c in [false, true] {
                    let mut add = native(true, true, c);
                    add.c = to_bcd(a) as u16;
                    adc(&mut add, to_bcd(b) as u16);
                    let sum = a + b + u32::from(c);
                    assert_eq!(
                        u32::from(add.c),
                        to_bcd(sum % 10_000),
                        "ADC {a} + {b} carry={c}"
                    );
                    assert_eq!(add.flag_c, sum >= 10_000, "ADC carry {a} + {b} carry={c}");

                    let mut sub = native(true, true, c);
                    sub.c = to_bcd(a) as u16;
                    sbc(&mut sub, to_bcd(b) as u16);
                    let raw = a as i32 - b as i32 - i32::from(!c);
                    let (expected, no_borrow) = if raw < 0 {
                        (raw + 10_000, false)
                    } else {
                        (raw, true)
                    };
                    assert_eq!(
                        u32::from(sub.c),
                        to_bcd(expected as u32),
                        "SBC {a} - {b} carry={c}"
                    );
                    assert_eq!(sub.flag_c, no_borrow, "SBC borrow {a} - {b} carry={c}");
                }
            }
        }
    }
}
