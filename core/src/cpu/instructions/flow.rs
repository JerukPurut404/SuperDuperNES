//! Branches, jumps, and subroutine calls (milestone 3b).
//!
//! Timing (all ASSUMPTION, from memory, to be checked against a reference):
//! - A taken branch costs one internal cycle. In emulation mode, a taken
//!   branch whose target is on another 256-byte page costs one more.
//! - JSR and JSL spend one internal cycle after the operand, before pushing.
//! - JMP (addr,X) and JSR (addr,X) spend one internal cycle before the
//!   pointer read. The exact order of pushes and reads in JSR (addr,X) is
//!   approximated.
//! - RTS and RTL spend one internal cycle to start, and RTS one more at the end.

use crate::machine::Machine;

impl Machine {
    /// Shared body of the eight branches with an 8-bit offset (BRA, BCC, BCS,
    /// BEQ, BNE, BMI, BPL, BVC, BVS). The offset is read even when the branch
    /// is not taken.
    pub(super) fn branch_8(&mut self, taken: bool) {
        let offset = self.fetch8() as i8 as i16;
        self.branch_to(offset, taken);
    }

    /// BRL (82): a branch with a 16-bit offset. Always taken.
    /// ASSUMPTION: fixed 4 cycles (opcode, two operand bytes, one internal
    /// cycle). Unlike the 8-bit branches, it takes no page-cross penalty.
    pub(super) fn branch_long(&mut self) {
        let offset = self.fetch16() as i16;
        self.internal_cycle();
        self.cpu.regs.pc = self.cpu.regs.pc.wrapping_add_signed(offset);
    }

    /// Move PC by a signed offset. The address wraps within the current bank.
    fn branch_to(&mut self, offset: i16, taken: bool) {
        if !taken {
            return;
        }
        let old = self.cpu.regs.pc;
        let new = old.wrapping_add_signed(offset);
        self.internal_cycle();
        // ASSUMPTION: emulation-mode page-cross penalty.
        if self.cpu.regs.flag_e && ((old ^ new) & 0xFF00) != 0 {
            self.internal_cycle();
        }
        self.cpu.regs.pc = new;
    }

    /// Address of `offset` inside the program bank (PB).
    fn pb_addr(&self, offset: u16) -> u32 {
        (u32::from(self.cpu.regs.pb) << 16) | u32::from(offset)
    }

    /// Set PB and PC from a 24-bit address. Truncation is intended.
    fn jump_to_long(&mut self, target: u32) {
        self.cpu.regs.pb = (target >> 16) as u8;
        self.cpu.regs.pc = target as u16;
    }

    /// JMP addr (4C): replace PC, keep PB.
    pub(super) fn jmp_absolute(&mut self) {
        self.cpu.regs.pc = self.fetch16();
    }

    /// JMP long (5C): replace PB and PC.
    pub(super) fn jmp_long(&mut self) {
        let target = self.fetch24();
        self.jump_to_long(target);
    }

    /// JMP (addr) (6C): the 16-bit pointer is in bank 0.
    pub(super) fn jmp_indirect(&mut self) {
        let pointer = self.fetch16();
        self.cpu.regs.pc = self.read16(u32::from(pointer));
    }

    /// JMP (addr,X) (7C): the pointer is in the program bank, after adding X.
    pub(super) fn jmp_indexed_indirect(&mut self) {
        let base = self.fetch16();
        self.internal_cycle();
        let pointer = self.pb_addr(base.wrapping_add(self.cpu.regs.x));
        self.cpu.regs.pc = self.read16(pointer);
    }

    /// JML [addr] (DC): the 24-bit pointer is in bank 0.
    pub(super) fn jml_indirect(&mut self) {
        let base = self.fetch16();
        let pc = self.read16(u32::from(base));
        let pb = self.read(u32::from(base.wrapping_add(2)));
        self.cpu.regs.pc = pc;
        self.cpu.regs.pb = pb;
    }

    /// JSR addr (20): push the address of JSR's last byte, then jump.
    pub(super) fn jsr_absolute(&mut self) {
        let target = self.fetch16();
        self.internal_cycle();
        let ret = self.cpu.regs.pc.wrapping_sub(1);
        self.push16(ret);
        self.cpu.regs.pc = target;
    }

    /// JSR (addr,X) (FC): push the return address, then read the pointer in
    /// the program bank.
    pub(super) fn jsr_indexed_indirect(&mut self) {
        let base = self.fetch16();
        self.internal_cycle();
        let ret = self.cpu.regs.pc.wrapping_sub(1);
        self.push16(ret);
        let pointer = self.pb_addr(base.wrapping_add(self.cpu.regs.x));
        self.cpu.regs.pc = self.read16(pointer);
    }

    /// JSL long (22): push PB, then the return address, then jump to the new bank.
    pub(super) fn jsl(&mut self) {
        let target = self.fetch24();
        self.internal_cycle();
        let pb = self.cpu.regs.pb;
        self.push8(pb);
        let ret = self.cpu.regs.pc.wrapping_sub(1);
        self.push16(ret);
        self.jump_to_long(target);
    }

    /// RTS (60): pull the return address and add one. 6 cycles.
    pub(super) fn rts(&mut self) {
        self.internal_cycle();
        let ret = self.pull16();
        self.internal_cycle();
        self.cpu.regs.pc = ret.wrapping_add(1);
    }

    /// RTL (6B): pull the return address and bank, add one to the address.
    /// The bank byte is pulled without its own internal cycle, so RTL is 6 cycles.
    pub(super) fn rtl(&mut self) {
        self.internal_cycle();
        let ret = self.pull16();
        let pb = self.pull_raw();
        self.cpu.regs.pb = pb;
        self.cpu.regs.pc = ret.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use crate::machine::Machine;

    const PROGRAM: u32 = 0x7E_4000;

    /// Write bytes into WRAM at `base`. Costs no clock.
    fn load_at(m: &mut Machine, base: u32, code: &[u8]) {
        for (i, byte) in code.iter().enumerate() {
            m.bus.write(base + i as u32, *byte);
        }
    }

    /// Code at $7E:4000, PC pointing at it, clock cleared.
    fn machine_at(code: &[u8]) -> Machine {
        let mut m = Machine::new();
        load_at(&mut m, PROGRAM, code);
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x4000;
        m.bus.clock = 0;
        m
    }

    #[test]
    fn bra_skips_forward_and_costs_three_cycles() {
        // BRA +2 from $4000: operand ends at $4002, target is $4004.
        let mut m = machine_at(&[0x80, 0x02, 0xE8, 0xE8, 0xE8]);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4004);
        assert_eq!(m.bus.clock, 24); // fetch, fetch, internal
    }

    #[test]
    fn bne_not_taken_costs_two_cycles() {
        let mut m = machine_at(&[0xD0, 0x10]);
        m.cpu.regs.flag_z = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4002);
        assert_eq!(m.bus.clock, 16);
    }

    #[test]
    fn beq_taken_backwards() {
        // BEQ -2 from $4000: operand ends at $4002, target is $4000.
        let mut m = machine_at(&[0xF0, 0xFE]);
        m.cpu.regs.flag_z = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4000);
    }

    #[test]
    fn taken_branch_across_a_page_costs_extra_in_emulation() {
        let mut m = Machine::new();
        load_at(&mut m, 0x7E_40F0, &[0x80, 0x20]); // BRA +$20 near a page edge
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x40F0;
        m.bus.clock = 0;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4112);
        assert_eq!(m.bus.clock, 32); // fetch, fetch, internal, page-cross internal
    }

    #[test]
    fn brl_takes_a_16_bit_offset_and_costs_four_cycles() {
        let mut m = machine_at(&[0x82, 0x00, 0x01]); // BRL +$0100
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4103);
        assert_eq!(m.bus.clock, 32);
    }

    #[test]
    fn jsr_pushes_return_minus_one_and_rts_resumes_after_the_call() {
        let mut m = machine_at(&[0x20, 0x10, 0x40]); // JSR $4010
        load_at(&mut m, 0x7E_4010, &[0x60]); // RTS
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4010);
        assert_eq!(m.cpu.regs.sp, 0x01FD);
        // Return address $4002 is pushed high byte first.
        assert_eq!(m.bus.peek(0x0001FF), 0x40);
        assert_eq!(m.bus.peek(0x0001FE), 0x02);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4003);
        assert_eq!(m.cpu.regs.sp, 0x01FF);
    }

    #[test]
    fn jsl_switches_bank_and_rtl_returns_to_the_next_instruction() {
        let mut m = machine_at(&[0x22, 0x00, 0x50, 0x7F]); // JSL $7F:5000
        load_at(&mut m, 0x7F_5000, &[0x6B]); // RTL
        m.step().unwrap();
        assert_eq!((m.cpu.regs.pb, m.cpu.regs.pc), (0x7F, 0x5000));
        m.step().unwrap();
        assert_eq!((m.cpu.regs.pb, m.cpu.regs.pc), (0x7E, 0x4004));
    }

    #[test]
    fn jmp_absolute_stays_in_the_program_bank() {
        let mut m = machine_at(&[0x4C, 0x34, 0x12]);
        m.step().unwrap();
        assert_eq!((m.cpu.regs.pb, m.cpu.regs.pc), (0x7E, 0x1234));
    }

    #[test]
    fn jml_long_sets_bank_and_address() {
        let mut m = machine_at(&[0x5C, 0x00, 0x80, 0x01]);
        m.step().unwrap();
        assert_eq!((m.cpu.regs.pb, m.cpu.regs.pc), (0x01, 0x8000));
    }

    #[test]
    fn jmp_indirect_reads_the_pointer_from_bank_zero() {
        let mut m = machine_at(&[0x6C, 0x00, 0x02]); // JMP ($0200)
        m.bus.write(0x0000_0200, 0x34);
        m.bus.write(0x0000_0201, 0x12);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x1234);
    }

    #[test]
    fn jml_indirect_loads_bank_and_address_from_bank_zero() {
        let mut m = machine_at(&[0xDC, 0x00, 0x02]); // JML [$0200]
        m.bus.write(0x0000_0200, 0x00);
        m.bus.write(0x0000_0201, 0x90);
        m.bus.write(0x0000_0202, 0x01);
        m.step().unwrap();
        assert_eq!((m.cpu.regs.pb, m.cpu.regs.pc), (0x01, 0x9000));
    }

    #[test]
    fn jmp_indexed_indirect_adds_x_before_the_read() {
        let mut m = machine_at(&[0x7C, 0x00, 0x02]); // JMP ($0200,X)
        m.cpu.regs.x = 0x0002;
        m.bus.write(0x7E_0202, 0x78);
        m.bus.write(0x7E_0203, 0x56);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x5678);
    }
}
