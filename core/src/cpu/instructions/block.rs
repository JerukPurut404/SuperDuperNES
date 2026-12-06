//! Block moves (milestone 3e): MVN ($54) and MVP ($44).
//!
//! Each execution moves one byte. The instruction is not finished until C
//! reaches $FFFF, so PC stays on the opcode between bytes and an interrupt
//! can land between any two bytes. C holds the byte count minus one, so
//! C = $0000 moves one byte and C = $FFFF moves 65536.
//!
//! Operand order: the first operand byte is the destination bank and the
//! second is the source bank (`54 dst src`).
//! ASSUMPTION: operand order, from memory. Confirm against the W65C816S table.
//!
//! ASSUMPTION (timing): seven cycles per byte: opcode fetch, two operand
//! fetches, one read, one write, two internal cycles. Confirm against the table.
//!
//! ASSUMPTION: DBR takes the destination bank only when the move finishes,
//! not after every byte.

use crate::machine::Machine;

impl Machine {
    /// MVN (54) when `forward`, MVP (44) otherwise.
    ///
    /// `opcode_address` is PB:PC of the opcode. The opcode has already been
    /// fetched, so PC points at the destination-bank operand.
    pub(super) fn block_move(&mut self, opcode_address: u32, forward: bool) {
        let dst_bank = self.fetch8();
        let src_bank = self.fetch8();
        let src = (u32::from(src_bank) << 16) | u32::from(self.cpu.regs.x);
        let dst = (u32::from(dst_bank) << 16) | u32::from(self.cpu.regs.y);

        let byte = self.read(src);
        self.write(dst, byte);
        self.internal_cycle();
        self.internal_cycle();

        // X and Y step within their bank. set_x and set_y drop the high byte
        // in 8-bit index mode, so the index wraps inside one byte there.
        let step: i16 = if forward { 1 } else { -1 };
        let x = self.cpu.regs.x.wrapping_add_signed(step);
        self.cpu.regs.set_x(x);
        let y = self.cpu.regs.y.wrapping_add_signed(step);
        self.cpu.regs.set_y(y);
        self.cpu.regs.c = self.cpu.regs.c.wrapping_sub(1);

        if self.cpu.regs.c == 0xFFFF {
            self.cpu.regs.db = dst_bank;
        } else {
            // Re-run the opcode on the next step. PB is unchanged, so the
            // low 16 bits of the opcode address are the PC.
            self.cpu.regs.pc = opcode_address as u16;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::machine::Machine;

    const PROGRAM: u32 = 0x7E_4000;

    /// Code at $7E:4000, PC on it, native mode with 16-bit C, X and Y.
    fn native_at(code: &[u8]) -> Machine {
        let mut m = Machine::new();
        for (i, byte) in code.iter().enumerate() {
            m.bus.write(PROGRAM + i as u32, *byte);
        }
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_m = false;
        m.cpu.regs.flag_x = false;
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x4000;
        m.bus.clock = 0;
        m
    }

    #[test]
    fn mvn_moves_one_byte_per_step_and_stays_on_the_opcode_until_done() {
        let mut m = native_at(&[0x54, 0x7E, 0x7E]); // MVN $7E,$7E
        m.bus.write(0x7E_1000, 0xAA);
        m.bus.write(0x7E_1001, 0xBB);
        m.bus.write(0x7E_1002, 0xCC);
        m.bus.clock = 0;
        m.cpu.regs.c = 2; // three bytes
        m.cpu.regs.x = 0x1000;
        m.cpu.regs.y = 0x2000;

        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4000); // still on the opcode
        assert_eq!(m.bus.peek(0x7E_2000), 0xAA);
        assert_eq!(m.cpu.regs.c, 1);

        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4000);
        assert_eq!(m.bus.peek(0x7E_2001), 0xBB);

        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4003); // past the three operand bytes
        assert_eq!(m.bus.peek(0x7E_2002), 0xCC);
        assert_eq!(m.cpu.regs.c, 0xFFFF);
        assert_eq!((m.cpu.regs.x, m.cpu.regs.y), (0x1003, 0x2003));
    }

    #[test]
    fn mvp_moves_downward_from_the_high_end() {
        let mut m = native_at(&[0x44, 0x7E, 0x7E]); // MVP $7E,$7E
        m.bus.write(0x7E_1002, 0x33);
        m.bus.clock = 0;
        m.cpu.regs.c = 0; // one byte
        m.cpu.regs.x = 0x1002;
        m.cpu.regs.y = 0x2002;
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x7E_2002), 0x33);
        assert_eq!((m.cpu.regs.x, m.cpu.regs.y), (0x1001, 0x2001));
        assert_eq!(m.cpu.regs.pc, 0x4003);
    }

    #[test]
    fn x_and_y_wrap_inside_their_banks_without_carrying_into_the_bank() {
        let mut m = native_at(&[0x54, 0x7E, 0x7E]);
        m.bus.write(0x7E_FFFF, 0x77);
        m.bus.clock = 0;
        m.cpu.regs.c = 1;
        m.cpu.regs.x = 0xFFFF;
        m.cpu.regs.y = 0x0000;
        m.step().unwrap(); // copies 7E:FFFF to 7E:0000
        assert_eq!(m.bus.peek(0x7E_0000), 0x77);
        assert_eq!((m.cpu.regs.x, m.cpu.regs.y), (0x0000, 0x0001));
        m.step().unwrap(); // copies 7E:0000 to 7E:0001
        assert_eq!(m.bus.peek(0x7E_0001), 0x77);
        assert_eq!(m.cpu.regs.pc, 0x4003);
    }

    #[test]
    fn with_an_8_bit_index_x_and_y_wrap_at_one_byte() {
        let mut m = native_at(&[0x54, 0x7E, 0x7E]);
        m.cpu.regs.flag_x = true;
        m.bus.write(0x7E_00FF, 0x42);
        m.bus.clock = 0;
        m.cpu.regs.c = 1;
        m.cpu.regs.x = 0x00FF;
        m.cpu.regs.y = 0x00FE;
        m.step().unwrap();
        assert_eq!((m.cpu.regs.x, m.cpu.regs.y), (0x0000, 0x00FF));
        assert_eq!(m.bus.peek(0x7E_00FE), 0x42);
    }

    #[test]
    fn db_takes_the_destination_bank_only_when_the_move_finishes() {
        let mut m = native_at(&[0x54, 0x7F, 0x7E]); // dst $7F, src $7E
        m.cpu.regs.db = 0x12;
        m.bus.clock = 0;
        m.cpu.regs.c = 1;
        m.cpu.regs.x = 0x1000;
        m.cpu.regs.y = 0x1000;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.db, 0x12);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.db, 0x7F);
    }

    #[test]
    fn each_byte_costs_seven_cycles_in_wram() {
        // ASSUMPTION: seven 8-clock WRAM accesses per byte.
        let mut m = native_at(&[0x54, 0x7E, 0x7E]);
        m.bus.clock = 0;
        m.cpu.regs.c = 1;
        m.cpu.regs.x = 0x1000;
        m.cpu.regs.y = 0x2000;
        m.step().unwrap();
        assert_eq!(m.clock(), 56);
        m.step().unwrap();
        assert_eq!(m.clock(), 112);
    }

    #[test]
    fn c_of_ffff_means_65536_bytes_so_one_step_does_not_finish() {
        let mut m = native_at(&[0x54, 0x7E, 0x7E]);
        m.bus.clock = 0;
        m.cpu.regs.c = 0xFFFF;
        m.cpu.regs.x = 0x1000;
        m.cpu.regs.y = 0x2000;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0xFFFE);
        assert_eq!(m.cpu.regs.pc, 0x4000);
    }
}
