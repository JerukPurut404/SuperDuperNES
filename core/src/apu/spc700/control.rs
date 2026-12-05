//! SPC700 control flow and bit operations: 1-bit instructions, branches,
//! compare-and-branch and loops, jumps, calls, returns, BRK, and the halts.
//!
//! Cycle counts come from the Clk column of the reference. The reference writes
//! branch costs as "untaken/taken"; `branch` takes the untaken cost and adds 2.
//!
//! ASSUMPTIONs (also listed in RUST-NOTES.md):
//! - Relative offsets are added to the address of the next instruction.
//! - Direct-page bit operands (aa.b) use the P-aware direct page, as other
//!   direct-page operands do.
//! - CBNE, DBNZ, BBS, BBC, CLR1, SET1, NOT1, MOV1 bit,C, jumps, calls and
//!   returns leave the flags unchanged. RETI restores PSW from the stack.
//! - OR1, AND1, EOR1 and MOV1 C,bit change only C.
//! - SLEEP costs 3 cycles and STOP 2 on their own step (instruction table), then the core halts.
//!   The reference gives no cycle count for them.
//!
//! The absolute bit form aaa.b takes two bytes, aa then ba. The address is
//! aa | ((ba & 0x1F) << 8) and the bit number is ba >> 5.

use super::{
    Spc700, SpcBus, FLAG_B, FLAG_C, FLAG_I, FLAG_N, FLAG_V, FLAG_Z, SLEEP_CYCLES, STOP_CYCLES,
};

/// Reads a 16-bit little-endian word. The high byte is at addr + 1, wrapping at 16 bits.
fn read_word(bus: &mut dyn SpcBus, addr: u16) -> u16 {
    let lo = bus.read(addr);
    let hi = bus.read(addr.wrapping_add(1));
    u16::from_le_bytes([lo, hi])
}

/// True when bit `bit` of `value` is set.
fn bit_is_set(value: u8, bit: u8) -> bool {
    (value & (1u8 << bit)) != 0
}

impl Spc700 {
    /// Control, branch, and bit opcodes. Returns None for opcodes this file does not own.
    pub(super) fn control_family(&mut self, bus: &mut dyn SpcBus, opcode: u8) -> Option<u8> {
        let cycles = match opcode {
            // Branches on flags. Untaken costs 2, taken costs 4.
            0x10 => self.branch(bus, !self.flag(FLAG_N), 2),
            0x30 => self.branch(bus, self.flag(FLAG_N), 2),
            0x50 => self.branch(bus, !self.flag(FLAG_V), 2),
            0x70 => self.branch(bus, self.flag(FLAG_V), 2),
            0x90 => self.branch(bus, !self.flag(FLAG_C), 2),
            0xB0 => self.branch(bus, self.flag(FLAG_C), 2),
            0xD0 => self.branch(bus, !self.flag(FLAG_Z), 2),
            0xF0 => self.branch(bus, self.flag(FLAG_Z), 2),
            0x2F => self.branch(bus, true, 2), // BRA

            // Compare and loop.
            0x2E => {
                let addr = self.dp(bus);
                let differ = bus.read(addr) != self.a;
                self.branch(bus, differ, 5)
            }
            0xDE => {
                let addr = self.dp_x(bus);
                let differ = bus.read(addr) != self.a;
                self.branch(bus, differ, 6)
            }
            0xFE => {
                self.y = self.y.wrapping_sub(1);
                self.branch(bus, self.y != 0, 4)
            }
            0x6E => {
                let addr = self.dp(bus);
                let value = bus.read(addr).wrapping_sub(1);
                bus.write(addr, value);
                self.branch(bus, value != 0, 5)
            }

            // Jumps, calls, returns, BRK.
            0x5F => {
                self.pc = self.fetch16(bus);
                3
            }
            0x1F => {
                let pointer = self.fetch16(bus).wrapping_add(u16::from(self.x));
                self.pc = read_word(bus, pointer);
                6
            }
            0x3F => {
                let target = self.fetch16(bus);
                let ret = self.pc;
                self.push_word(bus, ret);
                self.pc = target;
                8
            }
            0x4F => {
                let low = self.fetch(bus);
                let ret = self.pc;
                self.push_word(bus, ret);
                self.pc = 0xFF00 | u16::from(low);
                6
            }
            op if (op & 0x0F) == 0x01 => self.tcall(bus, op >> 4),
            0x6F => {
                self.pc = self.pull_word(bus);
                5
            }
            0x7F => {
                self.psw = self.pull(bus);
                self.pc = self.pull_word(bus);
                6
            }
            0x0F => self.brk(bus),

            // SLEEP and STOP both halt. Nothing wakes the SPC700 on the SNES.
            0xEF => {
                self.halted = true;
                SLEEP_CYCLES
            }
            0xFF => {
                self.halted = true;
                STOP_CYCLES
            }

            // 1-bit operations on absolute addresses.
            0xEA => self.not1(bus),
            0xCA => self.mov1_store(bus),
            0xAA => self.mov1_load(bus),
            0x0A => self.carry_from_bit(bus, 5, false, |c, m| c | m),
            0x2A => self.carry_from_bit(bus, 5, true, |c, m| c | m),
            0x4A => self.carry_from_bit(bus, 4, false, |c, m| c & m),
            0x6A => self.carry_from_bit(bus, 4, true, |c, m| c & m),
            0x8A => self.carry_from_bit(bus, 5, false, |c, m| c ^ m),

            // 1-bit operations on direct-page bytes, and BBS/BBC.
            // The bit number is in the top three bits of the opcode.
            _ => {
                let bit = opcode >> 5;
                match opcode & 0x1F {
                    0x02 => self.set_bit_dp(bus, bit, true),
                    0x12 => self.set_bit_dp(bus, bit, false),
                    0x03 => self.branch_on_bit(bus, bit, true),
                    0x13 => self.branch_on_bit(bus, bit, false),
                    _ => return None,
                }
            }
        };
        Some(cycles)
    }

    /// Reads the signed offset rr and branches when `taken`.
    /// Untaken costs `base`; taken costs `base + 2`.
    fn branch(&mut self, bus: &mut dyn SpcBus, taken: bool, base: u8) -> u8 {
        let offset = self.fetch(bus);
        if taken {
            self.pc = self.pc.wrapping_add_signed(i16::from(offset as i8));
            base + 2
        } else {
            base
        }
    }

    /// BBS (`when_set` true) and BBC (false). Operands: aa, then rr.
    fn branch_on_bit(&mut self, bus: &mut dyn SpcBus, bit: u8, when_set: bool) -> u8 {
        let addr = self.dp(bus);
        let set = bit_is_set(bus.read(addr), bit);
        self.branch(bus, set == when_set, 5)
    }

    /// CLR1 and SET1 on a direct-page byte: read, change one bit, write back.
    fn set_bit_dp(&mut self, bus: &mut dyn SpcBus, bit: u8, set: bool) -> u8 {
        let addr = self.dp(bus);
        let value = bus.read(addr);
        let mask = 1u8 << bit;
        bus.write(addr, if set { value | mask } else { value & !mask });
        4
    }

    /// Reads the aaa.b operand: aa, then ba.
    fn abs_bit(&mut self, bus: &mut dyn SpcBus) -> (u16, u8) {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        let addr = u16::from(lo) | (u16::from(hi & 0x1F) << 8);
        (addr, hi >> 5)
    }

    /// NOT1 aaa.b: toggle one bit.
    fn not1(&mut self, bus: &mut dyn SpcBus) -> u8 {
        let (addr, bit) = self.abs_bit(bus);
        let value = bus.read(addr) ^ (1u8 << bit);
        bus.write(addr, value);
        5
    }

    /// MOV1 aaa.b,C: store carry into one bit.
    fn mov1_store(&mut self, bus: &mut dyn SpcBus) -> u8 {
        let (addr, bit) = self.abs_bit(bus);
        let mask = 1u8 << bit;
        let value = bus.read(addr);
        let updated = if self.flag(FLAG_C) {
            value | mask
        } else {
            value & !mask
        };
        bus.write(addr, updated);
        6
    }

    /// MOV1 C,aaa.b: load one bit into carry.
    fn mov1_load(&mut self, bus: &mut dyn SpcBus) -> u8 {
        let (addr, bit) = self.abs_bit(bus);
        let set = bit_is_set(bus.read(addr), bit);
        self.set_flag(FLAG_C, set);
        4
    }

    /// OR1, AND1, EOR1 on carry. `invert` gives the "/" forms, which use NOT of the bit.
    fn carry_from_bit(
        &mut self,
        bus: &mut dyn SpcBus,
        cost: u8,
        invert: bool,
        combine: fn(bool, bool) -> bool,
    ) -> u8 {
        let (addr, bit) = self.abs_bit(bus);
        let operand = bit_is_set(bus.read(addr), bit) ^ invert;
        let carry = combine(self.flag(FLAG_C), operand);
        self.set_flag(FLAG_C, carry);
        cost
    }

    /// TCALL n: push the return address, then jump through the vector at $FFDE - 2n.
    fn tcall(&mut self, bus: &mut dyn SpcBus, n: u8) -> u8 {
        let ret = self.pc;
        self.push_word(bus, ret);
        self.pc = read_word(bus, 0xFFDE - 2 * u16::from(n));
        8
    }

    /// BRK: push PC, then PSW. Set B, clear I, jump through $FFDE.
    fn brk(&mut self, bus: &mut dyn SpcBus) -> u8 {
        let ret = self.pc;
        self.push_word(bus, ret);
        let flags = self.psw;
        self.push(bus, flags);
        self.set_flag(FLAG_B, true);
        self.set_flag(FLAG_I, false);
        self.pc = read_word(bus, 0xFFDE);
        8
    }

    /// Pushes a word high byte first, so the low byte sits at the lower address.
    fn push_word(&mut self, bus: &mut dyn SpcBus, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        self.push(bus, hi);
        self.push(bus, lo);
    }

    /// Pulls a word in the reverse order of `push_word`.
    fn pull_word(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let lo = self.pull(bus);
        let hi = self.pull(bus);
        u16::from_le_bytes([lo, hi])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat 64 KB RAM. Duplicated from spc700.rs and alu.rs; merge later.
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
        cpu.step(ram)
    }

    #[test]
    fn set1_and_clr1_change_one_bit_of_a_direct_page_byte() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0010, &[0x00]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x22, 0x10]), 4); // SET1 bit 1
        assert_eq!(ram.at(0x0010), 0x02);
        assert_eq!(run(&mut cpu, &mut ram, &[0x32, 0x10]), 4); // CLR1 bit 1
        assert_eq!(ram.at(0x0010), 0x00);
    }

    #[test]
    fn bbs_and_bbc_branch_on_one_bit() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0010, &[0x08]); // bit 3 set
                                  // BBS bit 3: opcode $63 (3 * $20 + $03), operands $10 and +5.
        assert_eq!(run(&mut cpu, &mut ram, &[0x63, 0x10, 0x05]), 7);
        assert_eq!(cpu.pc, 0x0208);
        // BBC bit 3 with the bit set: not taken.
        assert_eq!(run(&mut cpu, &mut ram, &[0x73, 0x10, 0x05]), 5);
        assert_eq!(cpu.pc, 0x0203);
    }

    #[test]
    fn absolute_bit_operands_use_aa_then_ba() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x1234, &[0x20]); // bit 5 set
                                  // Address $1234, bit 5: bytes $34, then $B2 ($12 | 5 << 5).
        assert_eq!(run(&mut cpu, &mut ram, &[0xAA, 0x34, 0xB2]), 4);
        assert!(cpu.flag(FLAG_C));
        assert_eq!(run(&mut cpu, &mut ram, &[0xEA, 0x34, 0xB2]), 5);
        assert_eq!(ram.at(0x1234), 0x00);
    }

    #[test]
    fn or1_and1_eor1_combine_with_carry() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x1234, &[0x20]); // bit 5 set
                                  // OR1 C,bit: C becomes 1.
        assert_eq!(run(&mut cpu, &mut ram, &[0x0A, 0x34, 0xB2]), 5);
        assert!(cpu.flag(FLAG_C));
        // EOR1 with the bit set: C toggles back to 0.
        assert_eq!(run(&mut cpu, &mut ram, &[0x8A, 0x34, 0xB2]), 5);
        assert!(!cpu.flag(FLAG_C));
        // AND1 C,/bit with C set and the bit set: NOT bit is 0, so C becomes 0.
        cpu.psw |= FLAG_C;
        assert_eq!(run(&mut cpu, &mut ram, &[0x6A, 0x34, 0xB2]), 4);
        assert!(!cpu.flag(FLAG_C));
    }

    #[test]
    fn flag_branches_cost_two_or_four() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        // BEQ +$10 with Z clear: not taken.
        assert_eq!(run(&mut cpu, &mut ram, &[0xF0, 0x10]), 2);
        assert_eq!(cpu.pc, 0x0202);
        // BEQ +$10 with Z set: taken, from 0x0202.
        cpu.psw |= FLAG_Z;
        assert_eq!(run(&mut cpu, &mut ram, &[0xF0, 0x10]), 4);
        assert_eq!(cpu.pc, 0x0212);
        // BNE -2 with Z clear: taken, back to 0x0200.
        cpu.psw &= !FLAG_Z;
        assert_eq!(run(&mut cpu, &mut ram, &[0xD0, 0xFE]), 4);
        assert_eq!(cpu.pc, 0x0200);
    }

    #[test]
    fn cbne_and_dbnz_branch_on_their_counters() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.a = 0x05;
        ram.put(0x0010, &[0x05]);
        // CBNE $10,+8: equal, not taken.
        assert_eq!(run(&mut cpu, &mut ram, &[0x2E, 0x10, 0x08]), 5);
        assert_eq!(cpu.pc, 0x0203);
        // Different: taken, from 0x0203.
        ram.put(0x0010, &[0x06]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x2E, 0x10, 0x08]), 7);
        assert_eq!(cpu.pc, 0x020B);
        // DBNZ Y: 2 to 1 is taken, 1 to 0 is not.
        cpu.y = 0x02;
        assert_eq!(run(&mut cpu, &mut ram, &[0xFE, 0x10]), 6);
        assert_eq!(cpu.y, 0x01);
        assert_eq!(run(&mut cpu, &mut ram, &[0xFE, 0x10]), 4);
        assert_eq!(cpu.y, 0x00);
        // DBNZ $10: 1 to 0 is not taken.
        ram.put(0x0010, &[0x01]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x6E, 0x10, 0x08]), 5);
        assert_eq!(ram.at(0x0010), 0x00);
    }

    #[test]
    fn cbne_indexed_uses_the_indexed_address() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.a = 0x33;
        cpu.x = 0x02;
        ram.put(0x0012, &[0x33]);
        // CBNE $10+X: $10 + 2 = $12 holds A, so not taken.
        assert_eq!(run(&mut cpu, &mut ram, &[0xDE, 0x10, 0x08]), 6);
        assert_eq!(cpu.pc, 0x0203);
    }

    #[test]
    fn call_pushes_the_return_address_and_ret_pops_it() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEF;
        assert_eq!(run(&mut cpu, &mut ram, &[0x3F, 0x00, 0x03]), 8);
        assert_eq!((cpu.pc, cpu.sp), (0x0300, 0xED));
        // Return address $0203: high byte at $01EF, low byte at $01EE.
        assert_eq!((ram.at(0x01EF), ram.at(0x01EE)), (0x02, 0x03));
        ram.put(0x0300, &[0x6F]); // RET
        cpu.pc = 0x0300;
        assert_eq!(cpu.step(&mut ram), 5);
        assert_eq!((cpu.pc, cpu.sp), (0x0203, 0xEF));
    }

    #[test]
    fn tcall_and_pcall_use_their_vectors() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEF;
        // TCALL 1 reads the vector at $FFDE - 2 = $FFDC.
        ram.put(0xFFDC, &[0x00, 0x40]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x11]), 8);
        assert_eq!(cpu.pc, 0x4000);
        // Return address is $0201, one byte after the opcode.
        assert_eq!((ram.at(0x01EF), ram.at(0x01EE)), (0x02, 0x01));
        cpu.sp = 0xEF;
        assert_eq!(run(&mut cpu, &mut ram, &[0x4F, 0x34]), 6);
        assert_eq!(cpu.pc, 0xFF34);
    }

    #[test]
    fn jumps_and_bra_set_pc() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0x5F, 0x00, 0x12]), 3);
        assert_eq!(cpu.pc, 0x1200);
        cpu.x = 0x04;
        ram.put(0x1304, &[0x78, 0x56]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x1F, 0x00, 0x13]), 6);
        assert_eq!(cpu.pc, 0x5678);
        assert_eq!(run(&mut cpu, &mut ram, &[0x2F, 0x10]), 4);
        assert_eq!(cpu.pc, 0x0212);
    }

    #[test]
    fn brk_pushes_pc_and_psw_then_reti_restores_them() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEF;
        cpu.psw = FLAG_I | FLAG_C;
        ram.put(0xFFDE, &[0x00, 0x70]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x0F]), 8);
        assert_eq!(cpu.pc, 0x7000);
        // PSW is pushed before B is set and I is cleared.
        assert_eq!(ram.at(0x01ED), FLAG_I | FLAG_C);
        assert_eq!((cpu.psw, cpu.sp), (FLAG_B | FLAG_C, 0xEC));
        // RETI pops PSW, then PC. Place $80 and return address $1234.
        ram.put(0x01ED, &[0x80, 0x34, 0x12]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x7F]), 6);
        assert_eq!((cpu.pc, cpu.psw, cpu.sp), (0x1234, 0x80, 0xEF));
    }

    #[test]
    fn stop_halts_the_core() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        assert_eq!(run(&mut cpu, &mut ram, &[0xFF]), STOP_CYCLES);
        assert!(cpu.halted);
    }
}
