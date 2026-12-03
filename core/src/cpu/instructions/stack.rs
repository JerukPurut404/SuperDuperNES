//! Stack operations (milestone 3b): push and pull, PHP/PLP, PHB/PLB, PHD/PLD,
//! PHK, and PEA/PEI/PER.
//!
//! The stack lives in bank 0. In emulation mode, `Registers::set_sp` locks the
//! high byte of SP to $01, so the stack wraps inside page one.
//!
//! ASSUMPTION (timing): each stack instruction spends one internal cycle before
//! its memory accesses. Each pull spends one more internal cycle before reading.

use crate::cpu::Registers;
use crate::machine::Machine;

impl Machine {
    // ---- Low-level push and pull. These have no opcode timing of their own. ----

    /// Write one byte at SP, then move SP down.
    pub(super) fn push8(&mut self, value: u8) {
        let sp = self.cpu.regs.sp;
        self.write(u32::from(sp), value);
        self.cpu.regs.set_sp(sp.wrapping_sub(1));
    }

    /// Push a 16-bit value high byte first, so it sits little-endian in memory.
    pub(super) fn push16(&mut self, value: u16) {
        self.push8((value >> 8) as u8);
        self.push8(value as u8); // low byte: truncation is intended
    }

    /// Move SP up, then read the byte there.
    pub(super) fn pull_raw(&mut self) -> u8 {
        let sp = self.cpu.regs.sp.wrapping_add(1);
        self.cpu.regs.set_sp(sp);
        self.read(u32::from(sp))
    }

    /// One-byte pull, with its internal cycle.
    pub(super) fn pull8(&mut self) -> u8 {
        self.internal_cycle();
        self.pull_raw()
    }

    /// Two-byte pull, with one internal cycle. The low byte comes off first.
    pub(super) fn pull16(&mut self) -> u16 {
        self.internal_cycle();
        let lo = self.pull_raw();
        let hi = self.pull_raw();
        u16::from_le_bytes([lo, hi])
    }

    // ---- Accumulator and index registers ----

    /// PHA (48). Pushes C's low byte in 8-bit mode, all of C in 16-bit mode.
    pub(super) fn push_a(&mut self) {
        self.internal_cycle();
        let c = self.cpu.regs.c;
        if self.cpu.regs.acc_is_8bit() {
            self.push8(c as u8); // low byte is A
        } else {
            self.push16(c);
        }
    }

    /// PLA (68). In 8-bit mode only the low byte changes. B is kept.
    pub(super) fn pull_a(&mut self) {
        self.internal_cycle();
        let wide = !self.cpu.regs.acc_is_8bit();
        let value = if wide {
            self.pull16()
        } else {
            u16::from(self.pull8())
        };
        let regs = &mut self.cpu.regs;
        regs.c = if wide {
            value
        } else {
            (regs.c & 0xFF00) | value
        };
        set_nz(regs, value, wide);
    }

    /// PHX (DA) when `from_x`, PHY (5A) otherwise. Width follows the index flag.
    pub(super) fn push_index(&mut self, from_x: bool) {
        self.internal_cycle();
        let value = if from_x {
            self.cpu.regs.x
        } else {
            self.cpu.regs.y
        };
        if self.cpu.regs.index_is_8bit() {
            self.push8(value as u8);
        } else {
            self.push16(value);
        }
    }

    /// PLX (FA) when `to_x`, PLY (7A) otherwise.
    pub(super) fn pull_index(&mut self, to_x: bool) {
        self.internal_cycle();
        let wide = !self.cpu.regs.index_is_8bit();
        let value = if wide {
            self.pull16()
        } else {
            u16::from(self.pull8())
        };
        let regs = &mut self.cpu.regs;
        if to_x {
            regs.x = value;
        } else {
            regs.y = value;
        }
        set_nz(regs, value, wide);
    }

    // ---- Status, banks, and direct page ----

    /// PHP (08): push the status byte.
    pub(super) fn push_p(&mut self) {
        self.internal_cycle();
        let p = self.cpu.regs.get_p();
        self.push8(p);
    }

    /// PLP (28): pull the status byte. `set_p` applies the emulation-mode rules.
    pub(super) fn pull_p(&mut self) {
        self.internal_cycle();
        let p = self.pull8();
        self.cpu.regs.set_p(p);
    }

    /// PHB (8B): push the data bank.
    pub(super) fn push_db(&mut self) {
        self.internal_cycle();
        let db = self.cpu.regs.db;
        self.push8(db);
    }

    /// PLB (AB): pull the data bank. N and Z follow the 8-bit value.
    pub(super) fn pull_db(&mut self) {
        self.internal_cycle();
        let value = self.pull8();
        let regs = &mut self.cpu.regs;
        regs.db = value;
        set_nz(regs, u16::from(value), false);
    }

    /// PHK (4B): push the program bank.
    pub(super) fn push_pb(&mut self) {
        self.internal_cycle();
        let pb = self.cpu.regs.pb;
        self.push8(pb);
    }

    /// PHD (0B): push the direct page register. Always 16 bits.
    pub(super) fn push_d(&mut self) {
        self.internal_cycle();
        let dp = self.cpu.regs.dp;
        self.push16(dp);
    }

    /// PLD (2B): pull the direct page register. N and Z come from 16 bits.
    pub(super) fn pull_d(&mut self) {
        self.internal_cycle();
        let value = self.pull16();
        let regs = &mut self.cpu.regs;
        regs.dp = value;
        set_nz(regs, value, true);
    }

    // ---- Push effective address ----

    /// PEA (F4): push the 16-bit operand itself. 5 cycles.
    pub(super) fn pea(&mut self) {
        let value = self.fetch16();
        self.push16(value);
    }

    /// PEI (dp) (D4): push the 16-bit pointer stored in the direct page. 6 cycles.
    /// The extra cycle when DL is nonzero is not modelled.
    pub(super) fn pei(&mut self) {
        let d = self.fetch8();
        let pointer = self.cpu.regs.dp.wrapping_add(u16::from(d));
        let value = self.read16(u32::from(pointer));
        self.push16(value);
    }

    /// PER (62): push PC plus a signed 16-bit offset. 6 cycles.
    pub(super) fn per(&mut self) {
        let offset = self.fetch16() as i16;
        self.internal_cycle();
        let value = self.cpu.regs.pc.wrapping_add_signed(offset);
        self.push16(value);
    }
}

/// N and Z from a value of the given width.
fn set_nz(regs: &mut Registers, value: u16, wide: bool) {
    let (sign, mask) = if wide {
        (0x8000, 0xFFFF)
    } else {
        (0x0080, 0x00FF)
    };
    regs.flag_n = (value & sign) != 0;
    regs.flag_z = (value & mask) == 0;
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
    fn pha_pla_keeps_the_b_byte_in_8bit_mode() {
        let mut m = machine_at(&[0x48, 0x68]); // PHA, PLA
        m.cpu.regs.c = 0x1234; // emulation mode: 8-bit accumulator
        m.step().unwrap();
        assert_eq!(m.cpu.regs.sp, 0x01FE);
        assert_eq!(m.bus.peek(0x0001FF), 0x34);
        m.cpu.regs.c = 0xFF00;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0xFF34);
        assert_eq!(m.cpu.regs.sp, 0x01FF);
    }

    #[test]
    fn pha_16bit_writes_high_byte_first() {
        let mut m = machine_at(&[0x48]);
        native(&mut m);
        m.cpu.regs.c = 0xBEEF;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.sp, 0x01FD);
        assert_eq!(m.bus.peek(0x0001FF), 0xBE);
        assert_eq!(m.bus.peek(0x0001FE), 0xEF);
    }

    #[test]
    fn pha_costs_three_cycles_in_8bit_mode() {
        let mut m = machine_at(&[0x48]);
        m.step().unwrap();
        assert_eq!(m.bus.clock, 24); // fetch, internal, write
    }

    #[test]
    fn emulation_stack_wraps_inside_page_one() {
        let mut m = machine_at(&[0x48]);
        m.cpu.regs.sp = 0x0100;
        m.cpu.regs.c = 0x0042;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.sp, 0x01FF);
        assert_eq!(m.bus.peek(0x000100), 0x42);
    }

    #[test]
    fn php_plp_restores_flags() {
        let mut m = machine_at(&[0x08, 0x18, 0x28]); // PHP, CLC, PLP
        native(&mut m);
        m.cpu.regs.flag_c = true;
        m.cpu.regs.flag_d = true;
        m.step().unwrap();
        m.step().unwrap();
        assert!(!m.cpu.regs.flag_c);
        m.step().unwrap();
        assert!(m.cpu.regs.flag_c);
        assert!(m.cpu.regs.flag_d);
    }

    #[test]
    fn phd_pld_round_trips_and_sets_nz() {
        let mut m = machine_at(&[0x0B, 0x2B]); // PHD, PLD
        native(&mut m);
        m.cpu.regs.dp = 0xD000;
        m.step().unwrap();
        m.cpu.regs.dp = 0x0000;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.dp, 0xD000);
        assert!(m.cpu.regs.flag_n);
        assert!(!m.cpu.regs.flag_z);
    }

    #[test]
    fn plb_loads_the_data_bank_and_sets_flags() {
        let mut m = machine_at(&[0xAB]); // PLB
        m.cpu.regs.sp = 0x01FE;
        m.bus.write(0x0001FF, 0x80);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.db, 0x80);
        assert!(m.cpu.regs.flag_n);
        assert!(!m.cpu.regs.flag_z);
    }

    #[test]
    fn pea_pushes_the_operand_itself() {
        let mut m = machine_at(&[0xF4, 0x34, 0x12]); // PEA #$1234
        m.step().unwrap();
        assert_eq!(m.cpu.regs.sp, 0x01FD);
        assert_eq!(m.bus.peek(0x0001FF), 0x12);
        assert_eq!(m.bus.peek(0x0001FE), 0x34);
    }

    #[test]
    fn per_pushes_pc_plus_offset() {
        let mut m = machine_at(&[0x62, 0x00, 0x01]); // PER +$0100
        m.step().unwrap();
        // PC after the operand is $4003, plus $0100 gives $4103.
        assert_eq!(m.bus.peek(0x0001FF), 0x41);
        assert_eq!(m.bus.peek(0x0001FE), 0x03);
    }

    #[test]
    fn phk_pushes_the_program_bank() {
        let mut m = machine_at(&[0x4B]);
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x0001FF), 0x7E);
    }

    #[test]
    fn phx_plx_round_trip_in_16bit_index_mode() {
        let mut m = machine_at(&[0xDA, 0xFA]); // PHX, PLX
        native(&mut m);
        m.cpu.regs.x = 0x1234;
        m.step().unwrap();
        m.cpu.regs.x = 0;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.x, 0x1234);
    }
}
