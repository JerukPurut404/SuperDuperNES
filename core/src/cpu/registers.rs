//! 65C816 register file and status flags.
//!
//! Width rules (where most 65816 emulators go wrong):
//! - The accumulator is 8-bit when M is set OR the CPU is in emulation mode.
//!   Otherwise it is 16-bit. C is B (high byte) : A (low byte).
//! - X and Y are 8-bit when the X flag is set OR in emulation mode. In 8-bit
//!   index mode their high bytes are always zero.
//! - In emulation mode the stack pointer is locked to page 1 ($0100-$01FF).

use crate::state::{StateError, StateReader, StateWriter};

// Bit positions of the P (status) register, used by get_p and set_p.
pub const FLAG_N: u8 = 0x80;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_M: u8 = 0x20;
pub const FLAG_X: u8 = 0x10;
pub const FLAG_D: u8 = 0x08;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_C: u8 = 0x01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registers {
    /// Full 16-bit accumulator: high byte is B, low byte is A.
    pub c: u16,
    pub x: u16,
    pub y: u16,
    pub sp: u16,
    pub dp: u16,
    pub pc: u16,
    /// Program bank: supplies bits 16-23 of instruction fetches.
    pub pb: u8,
    /// Data bank: supplies bits 16-23 of most data accesses.
    pub db: u8,

    pub flag_c: bool,
    pub flag_z: bool,
    pub flag_n: bool,
    pub flag_v: bool,
    pub flag_i: bool,
    pub flag_d: bool,
    /// M: 1 = 8-bit accumulator and memory (native mode only).
    pub flag_m: bool,
    /// X: 1 = 8-bit index registers (native mode only).
    pub flag_x: bool,
    /// E: 1 = emulation mode (6502-compatible). The CPU boots with E set.
    pub flag_e: bool,
}

fn bit(on: bool, mask: u8) -> u8 {
    if on {
        mask
    } else {
        0
    }
}

impl Registers {
    /// The register state at power-on or reset, before the reset vector is loaded.
    pub fn power_on() -> Self {
        Self {
            c: 0,
            x: 0,
            y: 0,
            sp: 0x01FF,
            dp: 0,
            pc: 0,
            pb: 0,
            db: 0,
            flag_c: false,
            flag_z: false,
            flag_n: false,
            flag_v: false,
            flag_i: true,
            flag_d: false,
            flag_m: true,
            flag_x: true,
            flag_e: true,
        }
    }

    /// Low byte of C.
    pub fn a(&self) -> u8 {
        self.c as u8
    }

    /// High byte of C.
    pub fn b(&self) -> u8 {
        (self.c >> 8) as u8
    }

    /// Replaces only the low byte, leaving B alone.
    pub fn set_a8(&mut self, value: u8) {
        self.c = (self.c & 0xFF00) | u16::from(value);
    }

    /// True when the accumulator is 8-bit (M set or emulation mode).
    pub fn acc_is_8bit(&self) -> bool {
        self.flag_e || self.flag_m
    }

    /// True when X and Y are 8-bit (X set or emulation mode).
    pub fn index_is_8bit(&self) -> bool {
        self.flag_e || self.flag_x
    }

    pub fn set_x(&mut self, value: u16) {
        self.x = if self.index_is_8bit() {
            value & 0x00FF
        } else {
            value
        };
    }

    pub fn set_y(&mut self, value: u16) {
        self.y = if self.index_is_8bit() {
            value & 0x00FF
        } else {
            value
        };
    }

    /// Stack pointer write. In emulation mode the high byte is forced to $01.
    pub fn set_sp(&mut self, value: u16) {
        self.sp = if self.flag_e {
            0x0100 | (value & 0x00FF)
        } else {
            value
        };
    }

    /// The 24-bit address of the next instruction byte: PB:PC.
    /// PC wraps inside the bank, so PB never changes on a PC overflow.
    pub fn program_address(&self) -> u32 {
        (u32::from(self.pb) << 16) | u32::from(self.pc)
    }

    pub fn set_nz8(&mut self, value: u8) {
        self.flag_z = value == 0;
        self.flag_n = (value & 0x80) != 0;
    }

    pub fn set_nz16(&mut self, value: u16) {
        self.flag_z = value == 0;
        self.flag_n = (value & 0x8000) != 0;
    }

    /// Packs the flags into the P byte.
    pub fn get_p(&self) -> u8 {
        bit(self.flag_n, FLAG_N)
            | bit(self.flag_v, FLAG_V)
            | bit(self.flag_m, FLAG_M)
            | bit(self.flag_x, FLAG_X)
            | bit(self.flag_d, FLAG_D)
            | bit(self.flag_i, FLAG_I)
            | bit(self.flag_z, FLAG_Z)
            | bit(self.flag_c, FLAG_C)
    }

    /// Unpacks the P byte, with the same rules PLP, REP, and SEP follow.
    pub fn set_p(&mut self, p: u8) {
        self.flag_n = (p & FLAG_N) != 0;
        self.flag_v = (p & FLAG_V) != 0;
        self.flag_m = (p & FLAG_M) != 0;
        self.flag_x = (p & FLAG_X) != 0;
        self.flag_d = (p & FLAG_D) != 0;
        self.flag_i = (p & FLAG_I) != 0;
        self.flag_z = (p & FLAG_Z) != 0;
        self.flag_c = (p & FLAG_C) != 0;
        // M and X are locked to 1 in emulation mode.
        if self.flag_e {
            self.flag_m = true;
            self.flag_x = true;
        }
        // Index registers in 8-bit mode have zero high bytes.
        if self.index_is_8bit() {
            self.x &= 0x00FF;
            self.y &= 0x00FF;
        }
    }

    /// The XCE instruction: swap the carry flag with the emulation flag.
    pub fn exchange_carry_emulation(&mut self) {
        std::mem::swap(&mut self.flag_c, &mut self.flag_e);
        if self.flag_e {
            self.flag_m = true;
            self.flag_x = true;
            self.x &= 0x00FF;
            self.y &= 0x00FF;
            self.sp = 0x0100 | (self.sp & 0x00FF);
        }
    }

    pub fn save(&self, out: &mut StateWriter) {
        out.put_u16(self.c);
        out.put_u16(self.x);
        out.put_u16(self.y);
        out.put_u16(self.sp);
        out.put_u16(self.dp);
        out.put_u16(self.pc);
        out.put_u8(self.pb);
        out.put_u8(self.db);
        out.put_u8(self.get_p());
        out.put_bool(self.flag_e);
    }

    pub fn load(&mut self, input: &mut StateReader) -> Result<(), StateError> {
        self.c = input.get_u16()?;
        self.x = input.get_u16()?;
        self.y = input.get_u16()?;
        self.sp = input.get_u16()?;
        self.dp = input.get_u16()?;
        self.pc = input.get_u16()?;
        self.pb = input.get_u8()?;
        self.db = input.get_u8()?;
        let p = input.get_u8()?;
        self.flag_e = input.get_bool()?;
        // Set E before P so the emulation-mode rules apply.
        self.set_p(p);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native() -> Registers {
        let mut r = Registers::power_on();
        r.flag_e = false;
        r
    }

    #[test]
    fn power_on_matches_hardware_reset_state() {
        let r = Registers::power_on();
        assert!(r.flag_e);
        assert!(r.flag_m && r.flag_x);
        assert_eq!(r.sp, 0x01FF);
        assert_eq!(r.get_p(), 0x34); // I | M | X
    }

    #[test]
    fn accumulator_halves_are_b_and_a() {
        let mut r = native();
        r.c = 0xBEEF;
        assert_eq!(r.a(), 0xEF);
        assert_eq!(r.b(), 0xBE);
        r.set_a8(0x12);
        assert_eq!(r.c, 0xBE12);
    }

    #[test]
    fn emulation_mode_forces_8bit_widths() {
        let mut r = Registers::power_on();
        r.flag_m = false;
        r.flag_x = false;
        assert!(r.acc_is_8bit());
        assert!(r.index_is_8bit());
    }

    #[test]
    fn native_mode_honours_m_and_x() {
        let mut r = native();
        r.flag_m = false;
        assert!(!r.acc_is_8bit());
        r.flag_x = true;
        assert!(r.index_is_8bit());
    }

    #[test]
    fn index_write_drops_high_byte_only_in_8bit_mode() {
        // Emulation mode (power-on state): index registers are 8-bit.
        let mut r = Registers::power_on();
        r.set_x(0x1234);
        assert_eq!(r.x, 0x0034);

        // Native mode with X=0: index registers are 16-bit.
        let mut r = Registers::power_on();
        r.flag_e = false;
        r.flag_x = false;
        r.set_x(0x1234);
        assert_eq!(r.x, 0x1234);
    }

    #[test]
    fn stack_pointer_is_locked_to_page_one_in_emulation() {
        let mut r = Registers::power_on();
        r.set_sp(0x1234);
        assert_eq!(r.sp, 0x0134);
        let mut n = native();
        n.set_sp(0x1234);
        assert_eq!(n.sp, 0x1234);
    }

    #[test]
    fn program_address_combines_pb_and_pc() {
        let mut r = native();
        r.pb = 0x12;
        r.pc = 0xFFFF;
        assert_eq!(r.program_address(), 0x12_FFFF);
    }

    #[test]
    fn plp_cannot_change_m_or_x_in_emulation() {
        let mut r = Registers::power_on();
        r.set_p(0x00);
        assert!(r.flag_m && r.flag_x);
        assert!(!r.flag_c);
    }

    #[test]
    fn native_set_p_round_trips_and_clears_index_high_bytes() {
        let mut r = native();
        r.x = 0x1234;
        r.set_p(0xFF);
        assert_eq!(r.get_p(), 0xFF);
        assert_eq!(r.x, 0x0034);
    }

    #[test]
    fn xce_swaps_carry_and_emulation_both_ways() {
        let mut r = Registers::power_on(); // E=1, C=0
        r.exchange_carry_emulation(); // enter native mode
        assert!(!r.flag_e);
        assert!(r.flag_c); // carry takes the old E value

        r.flag_m = false;
        r.flag_x = false;
        r.x = 0x1234;
        r.exchange_carry_emulation(); // back to emulation mode
        assert!(r.flag_e);
        assert!(!r.flag_c); // old E was 0
        assert!(r.flag_m && r.flag_x);
        assert_eq!(r.x, 0x0034);
    }

    #[test]
    fn nz_flags_follow_result() {
        let mut r = native();
        r.set_nz8(0);
        assert!(r.flag_z && !r.flag_n);
        r.set_nz16(0x8000);
        assert!(!r.flag_z && r.flag_n);
    }

    #[test]
    fn save_and_load_round_trip() {
        let mut r = Registers::power_on();
        // Native mode with 16-bit index registers. A full 16-bit X is only
        // a legal state when the X flag is 0.
        r.flag_e = false;
        r.flag_x = false;
        r.flag_m = true;
        r.c = 0xABCD;
        r.x = 0x1234;
        r.y = 0x0000;
        r.sp = 0x01FF;
        r.dp = 0x0000;
        r.pc = 0x0000;
        r.pb = 0x7E;
        r.db = 0x12;
        r.flag_c = true;
        r.flag_i = true;

        let mut w = StateWriter::new();
        r.save(&mut w);
        let mut reader = StateReader::new(w.into_bytes());
        let mut loaded = Registers::power_on();
        loaded.load(&mut reader).expect("load should succeed");

        assert_eq!(loaded, r);
    }
}
