//! SPC700 ALU opcodes (A2b): the eight-bit operations in every addressing
//! form, the compare forms of X and Y, shifts and rotates, INC and DEC, the
//! 16-bit YA operations, MUL, DIV, the BCD adjusts, XCN, and TSET1/TCLR1.
//!
//! `Spc700::step` in `spc700.rs` matches the A2a opcodes itself and sends
//! every other opcode to `alu_family`. An opcode outside this file gets None,
//! and `step` reports it as unimplemented.
//!
//! ASSUMPTIONS (also listed in RUST-NOTES.md):
//! - DAA and DAS use the common BCD-adjust steps. The reference gives flags only.
//! - DIV is exact when Y < X. The H flag and the overflow result (Y >= X) are
//!   not in the reference.
//! - SUBW's H flag uses the same no-borrow convention as SBC.

use super::{Spc700, SpcBus, FLAG_C, FLAG_H, FLAG_V};

/// The eight-bit binary operations, named by their base opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Or,
    And,
    Eor,
    Cmp,
    Adc,
    Sbc,
}

impl Op {
    /// The operation for an opcode's high three bits (`opcode & 0xE0`).
    fn from_base(base: u8) -> Option<Op> {
        match base {
            0x00 => Some(Op::Or),
            0x20 => Some(Op::And),
            0x40 => Some(Op::Eor),
            0x60 => Some(Op::Cmp),
            0x80 => Some(Op::Adc),
            0xA0 => Some(Op::Sbc),
            _ => None,
        }
    }

    /// CMP sets the flags and leaves its destination alone.
    fn stores(self) -> bool {
        self != Op::Cmp
    }
}

/// Shifts, rotates, and INC/DEC on memory or on A.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unary {
    Asl,
    Rol,
    Lsr,
    Ror,
    Dec,
    Inc,
}

impl Unary {
    fn from_base(base: u8) -> Option<Unary> {
        match base {
            0x00 => Some(Unary::Asl),
            0x20 => Some(Unary::Rol),
            0x40 => Some(Unary::Lsr),
            0x60 => Some(Unary::Ror),
            0x80 => Some(Unary::Dec),
            0xA0 => Some(Unary::Inc),
            _ => None,
        }
    }
}

impl Spc700 {
    /// Runs an opcode from this file. Returns its cycle count, or None if the
    /// opcode is not one of ours.
    pub(super) fn alu_family(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        if let Some(cycles) = self.compare_xy(bus, opcode) {
            return Some(cycles);
        }
        if let Some(cycles) = self.alu_8bit(bus, opcode) {
            return Some(cycles);
        }
        if let Some(cycles) = self.unary_family(bus, opcode) {
            return Some(cycles);
        }
        self.word_and_special(bus, opcode)
    }

    /// CMP X and CMP Y have opcodes outside the eight-bit pattern.
    fn compare_xy(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        let cycles = match opcode {
            0xC8 => {
                let v = self.fetch(bus);
                self.alu(Op::Cmp, self.x, v);
                2
            }
            0x3E => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.alu(Op::Cmp, self.x, v);
                3
            }
            0x1E => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.alu(Op::Cmp, self.x, v);
                4
            }
            0xAD => {
                let v = self.fetch(bus);
                self.alu(Op::Cmp, self.y, v);
                2
            }
            0x7E => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.alu(Op::Cmp, self.y, v);
                3
            }
            0x5E => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.alu(Op::Cmp, self.y, v);
                4
            }
            _ => return None,
        };
        Some(cycles)
    }

    /// The eight-bit forms. The low five opcode bits pick the addressing form,
    /// and the high three bits pick the operation.
    fn alu_8bit(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        let op = Op::from_base(opcode & 0xE0)?;
        let cycles = match opcode & 0x1F {
            0x04 => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                3
            }
            0x14 => {
                let addr = self.dp_x(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                4
            }
            0x05 => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                4
            }
            0x15 => {
                let addr = self.abs_x(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                5
            }
            0x06 => {
                let addr = self.ind_x();
                let v = bus.read(addr);
                self.op_a(op, v);
                3
            }
            0x16 => {
                let addr = self.abs_y(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                5
            }
            0x07 => {
                let addr = self.dp_ptr_x(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                6
            }
            0x17 => {
                let addr = self.dp_ptr_y(bus);
                let v = bus.read(addr);
                self.op_a(op, v);
                6
            }
            0x08 => {
                let v = self.fetch(bus);
                self.op_a(op, v);
                2
            }
            0x18 => {
                // Immediate first, then the destination address.
                let imm = self.fetch(bus);
                let addr = self.dp(bus);
                self.op_mem(bus, op, addr, imm);
                5
            }
            0x09 => {
                // Source address first, then destination.
                let src = self.dp(bus);
                let dst = self.dp(bus);
                let v = bus.read(src);
                self.op_mem(bus, op, dst, v);
                6
            }
            0x19 => {
                let v = bus.read(self.ind_y());
                let dst = self.ind_x();
                self.op_mem(bus, op, dst, v);
                5
            }
            _ => return None,
        };
        Some(cycles)
    }

    /// Shifts, rotates, and INC/DEC. The X and Y forms have their own opcodes
    /// because they fall outside the base pattern.
    fn unary_family(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        let cycles = match opcode {
            0x1D => {
                self.x = self.unary(Unary::Dec, self.x);
                2
            }
            0x3D => {
                self.x = self.unary(Unary::Inc, self.x);
                2
            }
            0xDC => {
                self.y = self.unary(Unary::Dec, self.y);
                2
            }
            0xFC => {
                self.y = self.unary(Unary::Inc, self.y);
                2
            }
            _ => {
                let kind = Unary::from_base(opcode & 0xE0)?;
                match opcode & 0x1F {
                    0x0B => {
                        let addr = self.dp(bus);
                        self.unary_mem(bus, kind, addr);
                        4
                    }
                    0x1B => {
                        let addr = self.dp_x(bus);
                        self.unary_mem(bus, kind, addr);
                        5
                    }
                    0x0C => {
                        let addr = self.fetch16(bus);
                        self.unary_mem(bus, kind, addr);
                        5
                    }
                    0x1C => {
                        self.a = self.unary(kind, self.a);
                        2
                    }
                    _ => return None,
                }
            }
        };
        Some(cycles)
    }

    /// The 16-bit YA operations, MUL, DIV, the BCD adjusts, XCN, TSET1, TCLR1.
    fn word_and_special(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        let cycles = match opcode {
            0x7A => {
                let aa = self.fetch(bus);
                let rhs = self.dp_word(bus, aa);
                let lhs = self.ya();
                let r = self.add16(lhs, rhs);
                self.set_ya(r);
                5
            }
            0x9A => {
                let aa = self.fetch(bus);
                let rhs = self.dp_word(bus, aa);
                let lhs = self.ya();
                let r = self.sub16(lhs, rhs);
                self.set_ya(r);
                5
            }
            0x5A => {
                let aa = self.fetch(bus);
                let rhs = self.dp_word(bus, aa);
                let lhs = self.ya();
                self.cmp16(lhs, rhs);
                4
            }
            0x3A => {
                let aa = self.fetch(bus);
                let v = self.dp_word(bus, aa).wrapping_add(1);
                self.set_nz16(v);
                self.put_dp_word(bus, aa, v);
                6
            }
            0x1A => {
                let aa = self.fetch(bus);
                let v = self.dp_word(bus, aa).wrapping_sub(1);
                self.set_nz16(v);
                self.put_dp_word(bus, aa, v);
                6
            }
            0x9E => {
                self.div();
                12
            }
            0xCF => {
                self.mul();
                9
            }
            0xDF => {
                self.daa();
                3
            }
            0xBE => {
                self.das();
                3
            }
            0x9F => {
                self.a = self.a.rotate_left(4);
                self.set_nz(self.a);
                5
            }
            0x4E => self.test_bits(bus, false),
            0x0E => self.test_bits(bus, true),
            _ => return None,
        };
        Some(cycles)
    }

    /// Applies `op` to `lhs` and `rhs`, sets the flags, and returns the result.
    /// For CMP the result is discarded by the caller.
    fn alu(&mut self, op: Op, lhs: u8, rhs: u8) -> u8 {
        match op {
            Op::Or => {
                let r = lhs | rhs;
                self.set_nz(r);
                r
            }
            Op::And => {
                let r = lhs & rhs;
                self.set_nz(r);
                r
            }
            Op::Eor => {
                let r = lhs ^ rhs;
                self.set_nz(r);
                r
            }
            Op::Cmp => {
                let r = lhs.wrapping_sub(rhs);
                self.set_nz(r);
                self.set_flag(FLAG_C, lhs >= rhs);
                r
            }
            Op::Adc => self.adc(lhs, rhs),
            Op::Sbc => self.sbc(lhs, rhs),
        }
    }

    fn adc(&mut self, lhs: u8, rhs: u8) -> u8 {
        let carry = u8::from(self.flag(FLAG_C));
        let r = lhs.wrapping_add(rhs).wrapping_add(carry);
        self.set_flag(
            FLAG_C,
            u16::from(lhs) + u16::from(rhs) + u16::from(carry) > 0xFF,
        );
        self.set_flag(FLAG_H, (lhs & 0x0F) + (rhs & 0x0F) + carry > 0x0F);
        self.set_flag(FLAG_V, (!(lhs ^ rhs) & (lhs ^ r) & 0x80) != 0);
        self.set_nz(r);
        r
    }

    /// SBC: lhs - rhs - borrow, where borrow is the inverse of C.
    /// H is set when there was no half-borrow out of bit 3.
    fn sbc(&mut self, lhs: u8, rhs: u8) -> u8 {
        let borrow = u8::from(!self.flag(FLAG_C));
        let r = lhs.wrapping_sub(rhs).wrapping_sub(borrow);
        self.set_flag(FLAG_C, u16::from(lhs) >= u16::from(rhs) + u16::from(borrow));
        self.set_flag(FLAG_H, (lhs & 0x0F) >= (rhs & 0x0F) + borrow);
        self.set_flag(FLAG_V, ((lhs ^ rhs) & (lhs ^ r) & 0x80) != 0);
        self.set_nz(r);
        r
    }

    /// A = A op v. CMP sets flags only.
    fn op_a(&mut self, op: Op, v: u8) {
        let r = self.alu(op, self.a, v);
        if op.stores() {
            self.a = r;
        }
    }

    /// [addr] = [addr] op v. CMP sets flags only.
    fn op_mem(&mut self, bus: &mut dyn SpcBus, op: Op, addr: u16, v: u8) {
        let lhs = bus.read(addr);
        let r = self.alu(op, lhs, v);
        if op.stores() {
            bus.write(addr, r);
        }
    }

    /// Shift, rotate, or INC/DEC on a value. Sets N and Z. Shifts and rotates
    /// set C; INC and DEC leave C alone.
    fn unary(&mut self, kind: Unary, v: u8) -> u8 {
        let r = match kind {
            Unary::Asl => {
                self.set_flag(FLAG_C, (v & 0x80) != 0);
                v << 1
            }
            Unary::Rol => {
                let carry_in = u8::from(self.flag(FLAG_C));
                self.set_flag(FLAG_C, (v & 0x80) != 0);
                (v << 1) | carry_in
            }
            Unary::Lsr => {
                self.set_flag(FLAG_C, (v & 0x01) != 0);
                v >> 1
            }
            Unary::Ror => {
                let carry_in = u8::from(self.flag(FLAG_C));
                self.set_flag(FLAG_C, (v & 0x01) != 0);
                (v >> 1) | (carry_in << 7)
            }
            Unary::Dec => v.wrapping_sub(1),
            Unary::Inc => v.wrapping_add(1),
        };
        self.set_nz(r);
        r
    }

    fn unary_mem(&mut self, bus: &mut dyn SpcBus, kind: Unary, addr: u16) {
        let v = bus.read(addr);
        let r = self.unary(kind, v);
        bus.write(addr, r);
    }

    /// YA as one 16-bit value: Y is the high byte, A the low byte.
    fn ya(&self) -> u16 {
        u16::from_le_bytes([self.a, self.y])
    }

    /// (Y): the byte at Y in the direct page. Fetches no operand.
    fn ind_y(&self) -> u16 {
        self.dp_base() | u16::from(self.y)
    }

    /// Writes a 16-bit value at aa in the direct page, low byte first.
    fn put_dp_word(&self, bus: &mut dyn SpcBus, aa: u8, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        bus.write(self.dp_base() | u16::from(aa), lo);
        bus.write(self.dp_base() | u16::from(aa.wrapping_add(1)), hi);
    }

    fn add16(&mut self, lhs: u16, rhs: u16) -> u16 {
        let (r, carry) = lhs.overflowing_add(rhs);
        self.set_flag(FLAG_C, carry);
        self.set_flag(FLAG_H, (lhs & 0x0FFF) + (rhs & 0x0FFF) > 0x0FFF);
        self.set_flag(FLAG_V, (!(lhs ^ rhs) & (lhs ^ r) & 0x8000) != 0);
        self.set_nz16(r);
        r
    }

    fn sub16(&mut self, lhs: u16, rhs: u16) -> u16 {
        let (r, borrow) = lhs.overflowing_sub(rhs);
        self.set_flag(FLAG_C, !borrow);
        // ASSUMPTION: H is "no borrow out of bit 11", as SBC uses for bit 3.
        self.set_flag(FLAG_H, (lhs & 0x0FFF) >= (rhs & 0x0FFF));
        self.set_flag(FLAG_V, ((lhs ^ rhs) & (lhs ^ r) & 0x8000) != 0);
        self.set_nz16(r);
        r
    }

    fn cmp16(&mut self, lhs: u16, rhs: u16) {
        let (r, borrow) = lhs.overflowing_sub(rhs);
        self.set_flag(FLAG_C, !borrow);
        self.set_nz16(r);
    }

    /// MUL YA: YA = Y * A. N and Z come from Y only.
    fn mul(&mut self) {
        let product = u16::from(self.y) * u16::from(self.a);
        self.set_ya(product);
        self.set_nz(self.y);
    }

    /// DIV YA,X: A = YA / X, Y = YA mod X.
    fn div(&mut self) {
        let ya = i32::from(self.ya());
        let x = i32::from(self.x);
        let y = i32::from(self.y);
        self.set_flag(FLAG_V, y >= x);
        // ASSUMPTION: H is not in the reference. This is the half-borrow test.
        self.set_flag(FLAG_H, (y & 0x0F) >= (x & 0x0F));
        let (q, r) = if y < 2 * x {
            // Exact when y < x, which the reference covers. When x <= y < 2x the
            // quotient is 9 bits, so truncating it to 8 bits is an ASSUMPTION.
            (ya / x, ya % x)
        } else {
            // ASSUMPTION: overflow result, from memory of a public description.
            let t = ya - 512 * x;
            let d = 256 - x;
            (255 - t / d, x + t % d)
        };
        self.a = q as u8;
        self.y = r as u8;
        self.set_nz(self.a);
    }

    /// DAA: decimal adjust after an addition. ASSUMPTION: standard algorithm.
    fn daa(&mut self) {
        let mut a = self.a;
        if self.flag(FLAG_C) || a > 0x99 {
            a = a.wrapping_add(0x60);
            self.set_flag(FLAG_C, true);
        }
        if self.flag(FLAG_H) || (a & 0x0F) > 9 {
            a = a.wrapping_add(0x06);
        }
        self.a = a;
        self.set_nz(a);
    }

    /// DAS: decimal adjust after a subtraction. ASSUMPTION: standard algorithm.
    fn das(&mut self) {
        let mut a = self.a;
        if !self.flag(FLAG_C) || a > 0x99 {
            a = a.wrapping_sub(0x60);
            self.set_flag(FLAG_C, false);
        }
        if !self.flag(FLAG_H) || (a & 0x0F) > 9 {
            a = a.wrapping_sub(0x06);
        }
        self.a = a;
        self.set_nz(a);
    }

    /// TSET1 (`set` = true) and TCLR1 (`set` = false) on a 16-bit address.
    /// N and Z follow CMP A,[addr] using the value before it changes.
    fn test_bits(&mut self, bus: &mut dyn SpcBus, set: bool) -> u8 {
        let addr = self.fetch16(bus);
        let v = bus.read(addr);
        let diff = self.a.wrapping_sub(v);
        self.set_nz(diff);
        let new = if set { v | self.a } else { v & !self.a };
        bus.write(addr, new);
        6
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apu::spc700::{FLAG_N, FLAG_Z};

    /// Flat 64 KB RAM. Copied from spc700.rs's tests; merge them later.
    struct FlatRam {
        bytes: Vec<u8>,
    }

    impl FlatRam {
        fn zeroed() -> Self {
            FlatRam {
                bytes: vec![0; 0x1_0000],
            }
        }

        fn put(&mut self, addr: u16, data: &[u8]) {
            let start = usize::from(addr);
            self.bytes[start..start + data.len()].copy_from_slice(data);
        }

        fn at(&self, addr: u16) -> u8 {
            self.bytes[usize::from(addr)]
        }
    }

    impl SpcBus for FlatRam {
        fn read(&mut self, addr: u16) -> u8 {
            self.bytes[usize::from(addr)]
        }

        fn write(&mut self, addr: u16, value: u8) {
            self.bytes[usize::from(addr)] = value;
        }
    }

    /// Places `code` at $0200 and runs one instruction there.
    fn run(cpu: &mut Spc700, ram: &mut FlatRam, code: &[u8]) -> u8 {
        ram.put(0x0200, code);
        cpu.pc = 0x0200;
        cpu.step(ram).expect("opcode should be implemented")
    }

    #[test]
    fn adc_immediate_sets_every_flag() {
        let mut cpu = Spc700 {
            a: 0x7F,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        let cycles = run(&mut cpu, &mut ram, &[0x88, 0x01]);
        assert_eq!((cpu.a, cycles), (0x80, 2));
        assert!(cpu.flag(FLAG_N) && cpu.flag(FLAG_V) && cpu.flag(FLAG_H));
        assert!(!cpu.flag(FLAG_Z) && !cpu.flag(FLAG_C));
    }

    #[test]
    fn adc_uses_carry_in_and_sets_carry_out() {
        let mut cpu = Spc700 {
            a: 0xFF,
            psw: FLAG_C,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        run(&mut cpu, &mut ram, &[0x88, 0x00]);
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag(FLAG_C) && cpu.flag(FLAG_Z) && cpu.flag(FLAG_H));
        assert!(!cpu.flag(FLAG_V));
    }

    #[test]
    fn sbc_borrow_follows_carry_and_half_borrow_into_h() {
        // Carry set: no borrow in. 0x10 - 0x01 = 0x0F, no borrow out, half borrow.
        let mut cpu = Spc700 {
            a: 0x10,
            psw: FLAG_C,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        run(&mut cpu, &mut ram, &[0xA8, 0x01]);
        assert_eq!(cpu.a, 0x0F);
        assert!(cpu.flag(FLAG_C));
        assert!(!cpu.flag(FLAG_H), "H is clear after a half borrow");

        // Carry clear: borrow in. 0x00 - 0x00 - 1 = 0xFF with a borrow out.
        let mut cpu = Spc700 {
            a: 0x00,
            ..Default::default()
        };
        run(&mut cpu, &mut ram, &[0xA8, 0x00]);
        assert_eq!(cpu.a, 0xFF);
        assert!(!cpu.flag(FLAG_C));
        assert!(cpu.flag(FLAG_N));
    }

    #[test]
    fn cmp_sets_carry_when_not_below_and_does_not_store() {
        let mut cpu = Spc700 {
            a: 0x05,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        run(&mut cpu, &mut ram, &[0x68, 0x05]);
        assert_eq!(cpu.a, 0x05);
        assert!(cpu.flag(FLAG_Z) && cpu.flag(FLAG_C));
    }

    #[test]
    fn logic_immediates_or_and_eor() {
        let mut cpu = Spc700 {
            a: 0x0F,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        run(&mut cpu, &mut ram, &[0x08, 0xF0]); // OR A,#$F0
        assert_eq!(cpu.a, 0xFF);
        assert!(cpu.flag(FLAG_N));
        run(&mut cpu, &mut ram, &[0x28, 0x0F]); // AND A,#$0F
        assert_eq!(cpu.a, 0x0F);
        assert!(!cpu.flag(FLAG_N));
        run(&mut cpu, &mut ram, &[0x48, 0x0F]); // EOR A,#$0F
        assert_eq!((cpu.a, cpu.flag(FLAG_Z)), (0x00, true));
    }

    #[test]
    fn cmp_x_and_y_immediate_and_direct() {
        let mut cpu = Spc700 {
            x: 0x10,
            y: 0x20,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        ram.put(0x0040, &[0x20]);
        assert_eq!(run(&mut cpu, &mut ram, &[0xC8, 0x10]), 2); // CMP X,#$10
        assert!(cpu.flag(FLAG_Z));
        assert_eq!(run(&mut cpu, &mut ram, &[0x7E, 0x40]), 3); // CMP Y,$40
        assert!(cpu.flag(FLAG_Z) && cpu.flag(FLAG_C));
        assert_eq!(cpu.x, 0x10);
    }

    #[test]
    fn memory_destination_forms_write_back_except_cmp() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0010, &[0x10]); // aa
        ram.put(0x0020, &[0x05]); // bb
                                  // OR [$10],[$20]: opcode 09, source byte first, then destination.
        assert_eq!(run(&mut cpu, &mut ram, &[0x09, 0x20, 0x10]), 6);
        assert_eq!(ram.at(0x0010), 0x15);
        // OR [$10],#$80: opcode 18, immediate first, then destination.
        assert_eq!(run(&mut cpu, &mut ram, &[0x18, 0x80, 0x10]), 5);
        assert_eq!(ram.at(0x0010), 0x95);
        // CMP [$10],[$20]: opcode 69 sets flags and stores nothing.
        run(&mut cpu, &mut ram, &[0x69, 0x20, 0x10]);
        assert_eq!(ram.at(0x0010), 0x95);
    }

    #[test]
    fn x_and_y_indirect_form_uses_both_pointers() {
        let mut cpu = Spc700 {
            x: 0x30,
            y: 0x31,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        ram.put(0x0030, &[0xF0]);
        ram.put(0x0031, &[0x3C]);
        // AND (X),(Y): opcode 39.
        assert_eq!(run(&mut cpu, &mut ram, &[0x39]), 5);
        assert_eq!(ram.at(0x0030), 0x30);
    }

    #[test]
    fn indexed_source_forms_read_the_right_address() {
        let mut cpu = Spc700 {
            x: 0x04,
            y: 0x02,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        ram.put(0x0044, &[0x11]); // $40 + X
        assert_eq!(run(&mut cpu, &mut ram, &[0x14, 0x40]), 4); // OR A,[$40+X]
        assert_eq!(cpu.a, 0x11);
        ram.put(0x1302, &[0x22]); // $1300 + Y
        assert_eq!(run(&mut cpu, &mut ram, &[0x16, 0x00, 0x13]), 5); // OR A,!$1300+Y
        assert_eq!(cpu.a, 0x33);
    }

    #[test]
    fn shifts_and_rotates_on_a() {
        let mut cpu = Spc700 {
            a: 0x81,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        run(&mut cpu, &mut ram, &[0x1C]); // ASL A
        assert_eq!(
            (cpu.a, cpu.flag(FLAG_C), cpu.flag(FLAG_N)),
            (0x02, true, false)
        );
        cpu.a = 0x80;
        run(&mut cpu, &mut ram, &[0x3C]); // ROL A, carry in set
        assert_eq!((cpu.a, cpu.flag(FLAG_C)), (0x01, true));
        cpu.a = 0x03;
        run(&mut cpu, &mut ram, &[0x5C]); // LSR A
        assert_eq!((cpu.a, cpu.flag(FLAG_C)), (0x01, true));
        cpu.a = 0x01;
        run(&mut cpu, &mut ram, &[0x7C]); // ROR A, carry in set
        assert_eq!(
            (cpu.a, cpu.flag(FLAG_C), cpu.flag(FLAG_N)),
            (0x80, true, true)
        );
    }

    #[test]
    fn shifts_on_memory_are_read_modify_write() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0030, &[0x40]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x0B, 0x30]), 4); // ASL $30
        assert_eq!((ram.at(0x0030), cpu.flag(FLAG_C)), (0x80, false));
        ram.put(0x4000, &[0x01]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x0C, 0x00, 0x40]), 5); // ASL !$4000
        assert_eq!(ram.at(0x4000), 0x02);
        assert!(!cpu.flag(FLAG_C) && !cpu.flag(FLAG_Z));
    }

    #[test]
    fn inc_and_dec_leave_carry_alone() {
        let mut cpu = Spc700 {
            a: 0xFF,
            psw: FLAG_C,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0xBC]), 2); // INC A
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag(FLAG_Z) && cpu.flag(FLAG_C));
        run(&mut cpu, &mut ram, &[0x1D]); // DEC X
        assert_eq!(
            (cpu.x, cpu.flag(FLAG_N), cpu.flag(FLAG_C)),
            (0xFF, true, true)
        );
    }

    #[test]
    fn addw_sets_half_carry_from_bit_11() {
        let mut cpu = Spc700 {
            a: 0xFF,
            y: 0x0F,
            ..Default::default()
        }; // YA = $0FFF
        let mut ram = FlatRam::zeroed();
        ram.put(0x0040, &[0x01, 0x00]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x7A, 0x40]), 5);
        assert_eq!((cpu.a, cpu.y), (0x00, 0x10));
        assert!(cpu.flag(FLAG_H));
        assert!(!cpu.flag(FLAG_C));
    }

    #[test]
    fn subw_and_cmpw_compare_words() {
        let mut cpu = Spc700 {
            a: 0x00,
            y: 0x10,
            ..Default::default()
        }; // YA = $1000
        let mut ram = FlatRam::zeroed();
        ram.put(0x0040, &[0x01, 0x00]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x9A, 0x40]), 5);
        assert_eq!((cpu.a, cpu.y), (0xFF, 0x0F));
        assert!(cpu.flag(FLAG_C), "no borrow");
        assert_eq!(run(&mut cpu, &mut ram, &[0x5A, 0x40]), 4); // CMPW YA,$40
        assert!(!cpu.flag(FLAG_Z));
        assert!(cpu.flag(FLAG_C));
    }

    #[test]
    fn incw_and_decw_work_on_a_direct_page_word() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0050, &[0xFF, 0xFF]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x3A, 0x50]), 6); // INCW $50
        assert_eq!((ram.at(0x0050), ram.at(0x0051)), (0x00, 0x00));
        assert!(cpu.flag(FLAG_Z) && !cpu.flag(FLAG_N));
        assert_eq!(run(&mut cpu, &mut ram, &[0x1A, 0x50]), 6); // DECW $50
        assert_eq!((ram.at(0x0050), ram.at(0x0051)), (0xFF, 0xFF));
        assert!(cpu.flag(FLAG_N) && !cpu.flag(FLAG_Z));
    }

    #[test]
    fn mul_puts_the_product_in_ya_and_flags_only_y() {
        let mut cpu = Spc700 {
            a: 0x34,
            y: 0x12,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0xCF]), 9);
        assert_eq!((cpu.y, cpu.a), (0x03, 0xA8)); // $12 * $34 = $03A8
        assert!(!cpu.flag(FLAG_N) && !cpu.flag(FLAG_Z));
    }

    #[test]
    fn div_with_a_quotient_that_fits() {
        let mut cpu = Spc700 {
            a: 100,
            x: 7,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0x9E]), 12);
        assert_eq!((cpu.a, cpu.y), (14, 2));
        assert!(!cpu.flag(FLAG_V));
    }

    #[test]
    fn div_overflow_sets_v_and_uses_the_assumed_formula() {
        // ASSUMPTION: the overflow result is not in the reference. Here
        // YA = $1000 and X = 8, so the formula gives A = $FF and Y = 8.
        let mut cpu = Spc700 {
            y: 0x10,
            x: 0x08,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0x9E]), 12);
        assert!(cpu.flag(FLAG_V));
        assert_eq!((cpu.a, cpu.y), (0xFF, 0x08));
    }

    #[test]
    fn daa_adjusts_a_bcd_sum() {
        // $99 + $01 = $9A binary. DAA gives $00 with carry: 99 + 1 = 100.
        let mut cpu = Spc700 {
            a: 0x9A,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0xDF]), 3);
        assert_eq!(cpu.a, 0x00);
        assert!(cpu.flag(FLAG_C) && cpu.flag(FLAG_Z));
    }

    #[test]
    fn das_adjusts_a_bcd_difference() {
        // $00 - $01 = $FF binary with a borrow. DAS gives $99 with the borrow kept.
        let mut cpu = Spc700 {
            a: 0xFF,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0xBE]), 3);
        assert_eq!(cpu.a, 0x99);
        assert!(!cpu.flag(FLAG_C));
    }

    #[test]
    fn xcn_swaps_nibbles() {
        let mut cpu = Spc700 {
            a: 0xAB,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0x9F]), 5);
        assert_eq!(cpu.a, 0xBA);
        assert!(cpu.flag(FLAG_N));
    }

    #[test]
    fn tset1_and_tclr1_write_through_a_mask_and_flag_like_cmp() {
        let mut cpu = Spc700 {
            a: 0x30,
            ..Default::default()
        };
        let mut ram = FlatRam::zeroed();
        ram.put(0x0300, &[0x0F]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x0E, 0x00, 0x03]), 6); // TSET1
        assert_eq!(ram.at(0x0300), 0x3F);
        assert!(
            !cpu.flag(FLAG_N) && !cpu.flag(FLAG_Z),
            "A - old value = $21"
        );
        assert_eq!(run(&mut cpu, &mut ram, &[0x4E, 0x00, 0x03]), 6); // TCLR1
        assert_eq!(ram.at(0x0300), 0x0F);
        assert!(cpu.flag(FLAG_N) && !cpu.flag(FLAG_Z), "A - old value = $F1");
        assert_eq!(cpu.a, 0x30);
    }

    #[test]
    fn opcodes_outside_this_file_are_not_claimed() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        for opcode in [0x0F, 0x10, 0x6E, 0x6F, 0xCB, 0xDE] {
            assert_eq!(
                cpu.alu_family(&mut ram, opcode),
                None,
                "opcode ${opcode:02X}"
            );
        }
    }
}
