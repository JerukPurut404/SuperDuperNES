//! Logic, compare, shift, and bit-test instructions (milestone 3c).
//!
//! Width rules:
//! - AND, ORA, EOR, CMP, and the memory forms of ASL/LSR/ROL/ROR, BIT, TSB,
//!   and TRB follow the accumulator width (M).
//! - CPX and CPY follow the index width (X).
//! - BIT #imm changes only Z. The other BIT forms also copy bits 7 and 6
//!   (or 15 and 14 at 16 bits) of memory into N and V.
//!
//! ASSUMPTION (timing): implied shifts spend one internal cycle. Memory
//! read-modify-write operations spend one internal cycle between the read and
//! the write, as INC and DEC do. TSB and TRB do the same.

use super::modes::Mode;
use crate::cpu::Registers;
use crate::machine::Machine;

/// The four shift and rotate operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shift {
    Asl,
    Lsr,
    Rol,
    Ror,
}

/// Bit mask and sign bit for a value of the given width.
fn masks(wide: bool) -> (u16, u16) {
    if wide {
        (0xFFFF, 0x8000)
    } else {
        (0x00FF, 0x0080)
    }
}

/// N and Z from a value of the given width.
fn set_nz(regs: &mut Registers, value: u16, wide: bool) {
    let (mask, sign) = masks(wide);
    regs.flag_n = (value & sign) != 0;
    regs.flag_z = (value & mask) == 0;
}

/// Apply a shift or rotate to a value of the given width. Sets C, N, Z and
/// returns the new value. Rust's `&` binds tighter than `==`, so the
/// parentheses here are for the reader, not the compiler.
fn shift_value(regs: &mut Registers, kind: Shift, value: u16, wide: bool) -> u16 {
    let (mask, sign) = masks(wide);
    let old_carry = regs.flag_c;
    let (result, carry_out) = match kind {
        Shift::Asl => ((value << 1) & mask, (value & sign) != 0),
        Shift::Lsr => (value >> 1, (value & 1) != 0),
        Shift::Rol => (
            ((value << 1) | u16::from(old_carry)) & mask,
            (value & sign) != 0,
        ),
        Shift::Ror => {
            let bit_in = if old_carry { sign } else { 0 };
            ((value >> 1) | bit_in, (value & 1) != 0)
        }
    };
    regs.flag_c = carry_out;
    set_nz(regs, result, wide);
    result
}

impl Machine {
    // ---- Accumulator helpers. Named to avoid clashing with ops.rs. ----

    /// The accumulator's bits at the given width. B is hidden in 8-bit mode.
    fn a_bits(&self, wide: bool) -> u16 {
        let (mask, _) = masks(wide);
        self.cpu.regs.c & mask
    }

    /// Store into A. In 8-bit mode only the low byte changes; B is kept.
    fn put_a(&mut self, value: u16, wide: bool) {
        let regs = &mut self.cpu.regs;
        regs.c = if wide {
            value
        } else {
            (regs.c & 0xFF00) | (value & 0x00FF)
        };
    }

    // ---- AND, ORA, EOR ----

    /// Shared body of AND, ORA, and EOR: A = A op operand, then N and Z.
    fn logic(&mut self, mode: Mode, op: fn(u16, u16) -> u16) {
        let wide = !self.cpu.regs.acc_is_8bit();
        let operand = self.read_operand(mode, wide);
        let result = op(self.a_bits(wide), operand);
        self.put_a(result, wide);
        set_nz(&mut self.cpu.regs, result, wide);
    }

    pub(super) fn and(&mut self, mode: Mode) {
        self.logic(mode, |a: u16, b: u16| a & b);
    }

    pub(super) fn ora(&mut self, mode: Mode) {
        self.logic(mode, |a: u16, b: u16| a | b);
    }

    pub(super) fn eor(&mut self, mode: Mode) {
        self.logic(mode, |a: u16, b: u16| a ^ b);
    }

    // ---- Compare ----

    /// Compare a register with the operand. Sets C, N, Z. The register is
    /// not changed. C means register >= operand, unsigned.
    fn compare(&mut self, mode: Mode, register: u16, wide: bool) {
        let (mask, _) = masks(wide);
        let operand = self.read_operand(mode, wide) & mask;
        let reg = register & mask;
        let diff = reg.wrapping_sub(operand) & mask;
        self.cpu.regs.flag_c = reg >= operand;
        set_nz(&mut self.cpu.regs, diff, wide);
    }

    pub(super) fn compare_a(&mut self, mode: Mode) {
        let wide = !self.cpu.regs.acc_is_8bit();
        let a = self.cpu.regs.c;
        self.compare(mode, a, wide);
    }

    pub(super) fn compare_x(&mut self, mode: Mode) {
        let wide = !self.cpu.regs.index_is_8bit();
        let x = self.cpu.regs.x;
        self.compare(mode, x, wide);
    }

    pub(super) fn compare_y(&mut self, mode: Mode) {
        let wide = !self.cpu.regs.index_is_8bit();
        let y = self.cpu.regs.y;
        self.compare(mode, y, wide);
    }

    // ---- Shifts and rotates ----

    /// Shift or rotate the accumulator (implied addressing).
    pub(super) fn shift_a(&mut self, kind: Shift) {
        self.internal_cycle();
        let wide = !self.cpu.regs.acc_is_8bit();
        let old = self.a_bits(wide);
        let new = shift_value(&mut self.cpu.regs, kind, old, wide);
        self.put_a(new, wide);
    }

    /// Shift or rotate a memory operand. Width follows M.
    pub(super) fn shift_memory(&mut self, kind: Shift, mode: Mode) {
        let wide = !self.cpu.regs.acc_is_8bit();
        let addr = self.effective(mode).addr;
        let old = self.read_at(addr, wide);
        self.internal_cycle();
        let new = shift_value(&mut self.cpu.regs, kind, old, wide);
        self.write_at(addr, wide, new);
    }

    // ---- BIT, TSB, TRB ----

    /// BIT (89 immediate, 24, 2C, 34, 3C). Z = (A AND M) == 0.
    /// The immediate form changes only Z.
    pub(super) fn bit(&mut self, mode: Mode) {
        let wide = !self.cpu.regs.acc_is_8bit();
        let (mask, sign) = masks(wide);
        let operand = self.read_operand(mode, wide) & mask;
        let a = self.a_bits(wide);
        self.cpu.regs.flag_z = (a & operand) == 0;
        if mode != Mode::Immediate {
            self.cpu.regs.flag_n = (operand & sign) != 0;
            self.cpu.regs.flag_v = (operand & (sign >> 1)) != 0;
        }
    }

    /// Shared body of TSB and TRB. Z comes from (memory AND A) before the update.
    fn test_and_modify(&mut self, mode: Mode, update: fn(u16, u16) -> u16) {
        let wide = !self.cpu.regs.acc_is_8bit();
        let addr = self.effective(mode).addr;
        let old = self.read_at(addr, wide);
        let a = self.a_bits(wide);
        self.cpu.regs.flag_z = (old & a) == 0;
        self.internal_cycle();
        let new = update(old, a);
        self.write_at(addr, wide, new);
    }

    /// TSB (04, 0C): memory = memory OR A.
    pub(super) fn tsb(&mut self, mode: Mode) {
        self.test_and_modify(mode, |m: u16, a: u16| m | a);
    }

    /// TRB (14, 1C): memory = memory AND NOT A.
    pub(super) fn trb(&mut self, mode: Mode) {
        self.test_and_modify(mode, |m: u16, a: u16| m & !a);
    }
}

#[cfg(test)]
mod tests {
    use crate::machine::Machine;

    const PROGRAM: u32 = 0x7E_4000;

    /// Code at $7E:4000, PC pointing at it, clock cleared.
    fn machine_at(code: &[u8]) -> Machine {
        let mut m = Machine::new();
        for (i, byte) in code.iter().enumerate() {
            m.bus.write(PROGRAM + i as u32, *byte);
        }
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x4000;
        m.bus.clock = 0;
        m
    }

    /// Native mode with 16-bit accumulator and index.
    fn native(m: &mut Machine) {
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_m = false;
        m.cpu.regs.flag_x = false;
    }

    #[test]
    fn and_immediate_8bit_keeps_b_byte() {
        let mut m = machine_at(&[0x29, 0x0F]); // AND #$0F
        m.cpu.regs.c = 0x12FF;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x120F);
        assert!(!m.cpu.regs.flag_z);
    }

    #[test]
    fn ora_and_eor_work_at_16_bits() {
        let mut m = machine_at(&[0x09, 0x0F, 0x0F, 0x49, 0xFF, 0xFF]); // ORA #$0F0F, EOR #$FFFF
        native(&mut m);
        m.cpu.regs.c = 0x00F0;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x0FFF);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0xF000);
        assert!(m.cpu.regs.flag_n);
    }

    #[test]
    fn cmp_equal_sets_z_and_c_and_keeps_a() {
        let mut m = machine_at(&[0xC9, 0x40]); // CMP #$40
        m.cpu.regs.c = 0x0040;
        m.step().unwrap();
        assert!(m.cpu.regs.flag_z);
        assert!(m.cpu.regs.flag_c);
        assert!(!m.cpu.regs.flag_n);
        assert_eq!(m.cpu.regs.c, 0x0040);
    }

    #[test]
    fn cmp_smaller_clears_carry_and_sets_negative() {
        let mut m = machine_at(&[0xC9, 0x20]); // CMP #$20
        m.cpu.regs.c = 0x0010;
        m.step().unwrap();
        assert!(!m.cpu.regs.flag_c);
        assert!(m.cpu.regs.flag_n);
        assert!(!m.cpu.regs.flag_z);
    }

    #[test]
    fn cpx_16bit_compares_the_full_index() {
        let mut m = machine_at(&[0xE0, 0xFF, 0x7F]); // CPX #$7FFF
        native(&mut m);
        m.cpu.regs.x = 0x8000;
        m.step().unwrap();
        assert!(m.cpu.regs.flag_c);
        assert!(!m.cpu.regs.flag_z);
        assert!(!m.cpu.regs.flag_n); // $8000 - $7FFF = $0001
    }

    #[test]
    fn asl_accumulator_moves_bit7_into_carry() {
        let mut m = machine_at(&[0x0A]); // ASL A, emulation mode
        m.cpu.regs.c = 0x0081;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x0002);
        assert!(m.cpu.regs.flag_c);
        assert!(!m.cpu.regs.flag_n);
    }

    #[test]
    fn ror_rotates_carry_into_bit_15_at_16_bits() {
        let mut m = machine_at(&[0x6A]); // ROR A
        native(&mut m);
        m.cpu.regs.c = 0x0002;
        m.cpu.regs.flag_c = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x8001);
        assert!(!m.cpu.regs.flag_c);
        assert!(m.cpu.regs.flag_n);
    }

    #[test]
    fn lsr_memory_is_read_modify_write() {
        let mut m = machine_at(&[0x46, 0x10]); // LSR $10
        m.bus.write(0x10, 0x03);
        m.bus.clock = 0; // the setup write above charged the clock
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x10), 0x01);
        assert!(m.cpu.regs.flag_c);
        // fetch, fetch, read, internal, write: five 8-cycle accesses (ASSUMPTION)
        assert_eq!(m.bus.clock, 40);
    }

    #[test]
    fn bit_immediate_changes_only_z() {
        let mut m = machine_at(&[0x89, 0xF0]); // BIT #$F0
        m.cpu.regs.c = 0x000F;
        m.cpu.regs.flag_n = true;
        m.cpu.regs.flag_v = true;
        m.step().unwrap();
        assert!(m.cpu.regs.flag_z);
        assert!(m.cpu.regs.flag_n);
        assert!(m.cpu.regs.flag_v);
    }

    #[test]
    fn bit_memory_copies_bits_7_and_6() {
        let mut m = machine_at(&[0x24, 0x10]); // BIT $10
        m.bus.write(0x10, 0xC0);
        m.bus.clock = 0;
        m.cpu.regs.c = 0x0001;
        m.step().unwrap();
        assert!(m.cpu.regs.flag_n);
        assert!(m.cpu.regs.flag_v);
        assert!(m.cpu.regs.flag_z); // $01 AND $C0 = 0
    }

    #[test]
    fn trb_clears_bits_and_tests_with_and() {
        let mut m = machine_at(&[0x14, 0x10]); // TRB $10
        m.bus.write(0x10, 0x3C);
        m.bus.clock = 0;
        m.cpu.regs.c = 0x000F;
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x10), 0x30);
        assert!(!m.cpu.regs.flag_z); // $3C AND $0F = $0C
    }

    #[test]
    fn tsb_sets_bits_and_z_reflects_the_and() {
        let mut m = machine_at(&[0x04, 0x10]); // TSB $10
        m.bus.write(0x10, 0x30);
        m.bus.clock = 0;
        m.cpu.regs.c = 0x000F;
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x10), 0x3F);
        assert!(m.cpu.regs.flag_z); // $30 AND $0F = 0
    }
}
