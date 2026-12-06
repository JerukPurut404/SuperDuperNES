//! Instruction execution, milestone 3a.
//!
//! `step` fetches one opcode and runs it. The `match` in `execute` is the
//! opcode table: each arm names the operation and the addressing mode. The
//! operation bodies live in `ops.rs`, and operand decoding lives in `modes.rs`.
//!
//! Opcodes not listed here return `Unimplemented`. Milestone 3b adds branches,
//! stack operations, and JMP/JSR/RTS.
//!
//! Timing assumptions are marked `ASSUMPTION` in code. `grep -rn ASSUMPTION core/src`
//! lists every one.

pub mod block;
pub mod flow;
pub mod interrupt;
pub mod logic;
pub mod modes;
pub mod ops;
pub mod stack;
use logic::Shift;

use crate::cpu::registers::{FLAG_C, FLAG_D, FLAG_I, FLAG_V};
use crate::machine::Machine;
use modes::Mode;

/// An opcode this build does not implement yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unimplemented {
    pub opcode: u8,
    /// PB:PC of the opcode byte.
    pub address: u32,
}

impl Machine {
    /// Runs one instruction, or one idle cycle while halted.
    ///
    /// Each boundary checks, in order: STP holds everything. WAI waits for any
    /// latched interrupt. A latched NMI, or an IRQ when I is clear, is taken
    /// before the next opcode fetch.
    ///
    /// On `Err`, the opcode byte has already been fetched and PC has moved past
    /// it. The caller should stop rather than keep stepping.
    pub fn step(&mut self) -> Result<(), Unimplemented> {
        if self.cpu.stopped {
            // ASSUMPTION: a stopped processor idles one internal cycle per step.
            self.internal_cycle();
            return Ok(());
        }
        if self.cpu.waiting {
            if !self.cpu.nmi_pending && !self.cpu.irq_pending {
                self.internal_cycle();
                return Ok(());
            }
            // WAI ends on any latched interrupt, even one that I masks.
            self.cpu.waiting = false;
        }
        if self.take_pending_interrupt() {
            return Ok(());
        }
        let address = self.cpu.regs.program_address();
        let opcode = self.fetch8();
        self.execute(opcode, address)
    }

    fn execute(&mut self, opcode: u8, address: u32) -> Result<(), Unimplemented> {
        use Mode::*;
        match opcode {
            // LDA
            0xA9 => self.load_a(Immediate),
            0xA5 => self.load_a(Direct),
            0xB5 => self.load_a(DirectX),
            0xAD => self.load_a(Absolute),
            0xBD => self.load_a(AbsoluteX),
            0xB9 => self.load_a(AbsoluteY),
            0xA1 => self.load_a(DirectIndexedIndirectX),
            0xB1 => self.load_a(DirectIndirectIndexedY),
            0xB2 => self.load_a(DirectIndirect),
            0xA7 => self.load_a(DirectIndirectLong),
            0xB7 => self.load_a(DirectIndirectLongIndexedY),
            0xAF => self.load_a(AbsoluteLong),
            0xBF => self.load_a(AbsoluteLongX),
            0xA3 => self.load_a(StackRelative),
            0xB3 => self.load_a(StackRelativeIndirectIndexedY),

            // LDX
            0xA2 => self.load_x(Immediate),
            0xA6 => self.load_x(Direct),
            0xB6 => self.load_x(DirectY),
            0xAE => self.load_x(Absolute),
            0xBE => self.load_x(AbsoluteY),

            // LDY
            0xA0 => self.load_y(Immediate),
            0xA4 => self.load_y(Direct),
            0xB4 => self.load_y(DirectX),
            0xAC => self.load_y(Absolute),
            0xBC => self.load_y(AbsoluteX),

            // STA
            0x85 => self.store_a(Direct),
            0x95 => self.store_a(DirectX),
            0x8D => self.store_a(Absolute),
            0x9D => self.store_a(AbsoluteX),
            0x99 => self.store_a(AbsoluteY),
            0x81 => self.store_a(DirectIndexedIndirectX),
            0x91 => self.store_a(DirectIndirectIndexedY),
            0x92 => self.store_a(DirectIndirect),
            0x87 => self.store_a(DirectIndirectLong),
            0x97 => self.store_a(DirectIndirectLongIndexedY),
            0x8F => self.store_a(AbsoluteLong),
            0x9F => self.store_a(AbsoluteLongX),
            0x83 => self.store_a(StackRelative),
            0x93 => self.store_a(StackRelativeIndirectIndexedY),

            // STX, STY, STZ
            0x86 => self.store_x(Direct),
            0x96 => self.store_x(DirectY),
            0x8E => self.store_x(Absolute),
            0x84 => self.store_y(Direct),
            0x94 => self.store_y(DirectX),
            0x8C => self.store_y(Absolute),
            0x64 => self.store_zero(Direct),
            0x74 => self.store_zero(DirectX),
            0x9C => self.store_zero(Absolute),
            0x9E => self.store_zero(AbsoluteX),

            // ADC
            0x69 => self.add_with_carry(Immediate),
            0x65 => self.add_with_carry(Direct),
            0x75 => self.add_with_carry(DirectX),
            0x6D => self.add_with_carry(Absolute),
            0x7D => self.add_with_carry(AbsoluteX),
            0x79 => self.add_with_carry(AbsoluteY),
            0x61 => self.add_with_carry(DirectIndexedIndirectX),
            0x71 => self.add_with_carry(DirectIndirectIndexedY),
            0x72 => self.add_with_carry(DirectIndirect),
            0x67 => self.add_with_carry(DirectIndirectLong),
            0x77 => self.add_with_carry(DirectIndirectLongIndexedY),
            0x6F => self.add_with_carry(AbsoluteLong),
            0x7F => self.add_with_carry(AbsoluteLongX),
            0x63 => self.add_with_carry(StackRelative),
            0x73 => self.add_with_carry(StackRelativeIndirectIndexedY),

            // SBC
            0xE9 => self.subtract_with_carry(Immediate),
            0xE5 => self.subtract_with_carry(Direct),
            0xF5 => self.subtract_with_carry(DirectX),
            0xED => self.subtract_with_carry(Absolute),
            0xFD => self.subtract_with_carry(AbsoluteX),
            0xF9 => self.subtract_with_carry(AbsoluteY),
            0xE1 => self.subtract_with_carry(DirectIndexedIndirectX),
            0xF1 => self.subtract_with_carry(DirectIndirectIndexedY),
            0xF2 => self.subtract_with_carry(DirectIndirect),
            0xE7 => self.subtract_with_carry(DirectIndirectLong),
            0xF7 => self.subtract_with_carry(DirectIndirectLongIndexedY),
            0xEF => self.subtract_with_carry(AbsoluteLong),
            0xFF => self.subtract_with_carry(AbsoluteLongX),
            0xE3 => self.subtract_with_carry(StackRelative),
            0xF3 => self.subtract_with_carry(StackRelativeIndirectIndexedY),

            // INC and DEC: accumulator, memory, index registers
            0x1A => self.step_accumulator(1),
            0x3A => self.step_accumulator(-1),
            0xE6 => self.step_memory(Direct, 1),
            0xF6 => self.step_memory(DirectX, 1),
            0xEE => self.step_memory(Absolute, 1),
            0xFE => self.step_memory(AbsoluteX, 1),
            0xC6 => self.step_memory(Direct, -1),
            0xD6 => self.step_memory(DirectX, -1),
            0xCE => self.step_memory(Absolute, -1),
            0xDE => self.step_memory(AbsoluteX, -1),
            0xE8 => self.step_x(1),
            0xCA => self.step_x(-1),
            0xC8 => self.step_y(1),
            0x88 => self.step_y(-1),

            // Transfers
            0xAA => self.tax(),
            0xA8 => self.tay(),
            0x8A => self.txa(),
            0x98 => self.tya(),
            0x9A => self.txs(),
            0xBA => self.tsx(),
            0x9B => self.txy(),
            0xBB => self.tyx(),
            0x5B => self.tcd(),
            0x7B => self.tdc(),
            0x1B => self.tcs(),
            0x3B => self.tsc(),
            0xEB => self.xba(),

            // Branches (flow.rs)
            0x80 => self.branch_8(true),                  // BRA
            0x82 => self.branch_long(),                   // BRL
            0x10 => self.branch_8(!self.cpu.regs.flag_n), // BPL
            0x30 => self.branch_8(self.cpu.regs.flag_n),  // BMI
            0x50 => self.branch_8(!self.cpu.regs.flag_v), // BVC
            0x70 => self.branch_8(self.cpu.regs.flag_v),  // BVS
            0x90 => self.branch_8(!self.cpu.regs.flag_c), // BCC
            0xB0 => self.branch_8(self.cpu.regs.flag_c),  // BCS
            0xD0 => self.branch_8(!self.cpu.regs.flag_z), // BNE
            0xF0 => self.branch_8(self.cpu.regs.flag_z),  // BEQ

            // Jumps and subroutines (flow.rs)
            0x4C => self.jmp_absolute(),             // JMP addr
            0x6C => self.jmp_indirect(),             // JMP (addr)
            0x7C => self.jmp_indexed_indirect(),     // JMP (addr,X)
            0x5C => self.jmp_long(),                 // JML addr
            0xDC => self.jml_indirect(),             // JML [addr]
            0x20 => self.jsr_absolute(),             // JSR addr
            0xFC => self.jsr_indexed_indirect(),     // JSR (addr,X)
            0x22 => self.jsl(),                      // JSL
            0x60 => self.rts(),                      // RTS
            0x6B => self.rtl(),                      // RTL
            0x54 => self.block_move(address, true),  // MVN
            0x44 => self.block_move(address, false), // MVP

            // Stack (stack.rs)
            0x48 => self.push_a(),          // PHA
            0x68 => self.pull_a(),          // PLA
            0xDA => self.push_index(true),  // PHX
            0xFA => self.pull_index(true),  // PLX
            0x5A => self.push_index(false), // PHY
            0x7A => self.pull_index(false), // PLY
            0x08 => self.push_p(),          // PHP
            0x28 => self.pull_p(),          // PLP
            0x8B => self.push_db(),         // PHB
            0xAB => self.pull_db(),         // PLB
            0x0B => self.push_d(),          // PHD
            0x2B => self.pull_d(),          // PLD
            0x4B => self.push_pb(),         // PHK
            0xF4 => self.pea(),             // PEA
            0xD4 => self.pei(),             // PEI
            0x62 => self.per(),             // PER

            // Flags, width control, NOP
            0x18 => self.change_flags(FLAG_C, false), // CLC
            0x38 => self.change_flags(FLAG_C, true),  // SEC
            0x58 => self.change_flags(FLAG_I, false), // CLI
            0x78 => self.change_flags(FLAG_I, true),  // SEI
            0xB8 => self.change_flags(FLAG_V, false), // CLV
            0xD8 => self.change_flags(FLAG_D, false), // CLD
            0xF8 => self.change_flags(FLAG_D, true),  // SED
            0xC2 => self.rep(),
            0xE2 => self.sep(),
            0xFB => self.xce(),
            0xEA => self.internal_cycle(), // NOP

            // Logic (logic.rs)
            0x29 => self.and(Mode::Immediate),
            0x25 => self.and(Mode::Direct),
            0x35 => self.and(Mode::DirectX),
            0x2D => self.and(Mode::Absolute),
            0x3D => self.and(Mode::AbsoluteX),
            0x39 => self.and(Mode::AbsoluteY),
            0x21 => self.and(Mode::DirectIndexedIndirectX),
            0x31 => self.and(Mode::DirectIndirectIndexedY),
            0x32 => self.and(Mode::DirectIndirect),
            0x27 => self.and(Mode::DirectIndirectLong),
            0x37 => self.and(Mode::DirectIndirectLongIndexedY),
            0x2F => self.and(Mode::AbsoluteLong),
            0x3F => self.and(Mode::AbsoluteLongX),
            0x23 => self.and(Mode::StackRelative),
            0x33 => self.and(Mode::StackRelativeIndirectIndexedY),

            0x09 => self.ora(Mode::Immediate),
            0x05 => self.ora(Mode::Direct),
            0x15 => self.ora(Mode::DirectX),
            0x0D => self.ora(Mode::Absolute),
            0x1D => self.ora(Mode::AbsoluteX),
            0x19 => self.ora(Mode::AbsoluteY),
            0x01 => self.ora(Mode::DirectIndexedIndirectX),
            0x11 => self.ora(Mode::DirectIndirectIndexedY),
            0x12 => self.ora(Mode::DirectIndirect),
            0x07 => self.ora(Mode::DirectIndirectLong),
            0x17 => self.ora(Mode::DirectIndirectLongIndexedY),
            0x0F => self.ora(Mode::AbsoluteLong),
            0x1F => self.ora(Mode::AbsoluteLongX),
            0x03 => self.ora(Mode::StackRelative),
            0x13 => self.ora(Mode::StackRelativeIndirectIndexedY),

            0x49 => self.eor(Mode::Immediate),
            0x45 => self.eor(Mode::Direct),
            0x55 => self.eor(Mode::DirectX),
            0x4D => self.eor(Mode::Absolute),
            0x5D => self.eor(Mode::AbsoluteX),
            0x59 => self.eor(Mode::AbsoluteY),
            0x41 => self.eor(Mode::DirectIndexedIndirectX),
            0x51 => self.eor(Mode::DirectIndirectIndexedY),
            0x52 => self.eor(Mode::DirectIndirect),
            0x47 => self.eor(Mode::DirectIndirectLong),
            0x57 => self.eor(Mode::DirectIndirectLongIndexedY),
            0x4F => self.eor(Mode::AbsoluteLong),
            0x5F => self.eor(Mode::AbsoluteLongX),
            0x43 => self.eor(Mode::StackRelative),
            0x53 => self.eor(Mode::StackRelativeIndirectIndexedY),

            // Compare (logic.rs)
            0xC9 => self.compare_a(Mode::Immediate),
            0xC5 => self.compare_a(Mode::Direct),
            0xD5 => self.compare_a(Mode::DirectX),
            0xCD => self.compare_a(Mode::Absolute),
            0xDD => self.compare_a(Mode::AbsoluteX),
            0xD9 => self.compare_a(Mode::AbsoluteY),
            0xC1 => self.compare_a(Mode::DirectIndexedIndirectX),
            0xD1 => self.compare_a(Mode::DirectIndirectIndexedY),
            0xD2 => self.compare_a(Mode::DirectIndirect),
            0xC7 => self.compare_a(Mode::DirectIndirectLong),
            0xD7 => self.compare_a(Mode::DirectIndirectLongIndexedY),
            0xCF => self.compare_a(Mode::AbsoluteLong),
            0xDF => self.compare_a(Mode::AbsoluteLongX),
            0xC3 => self.compare_a(Mode::StackRelative),
            0xD3 => self.compare_a(Mode::StackRelativeIndirectIndexedY),
            0xE0 => self.compare_x(Mode::Immediate),
            0xE4 => self.compare_x(Mode::Direct),
            0xEC => self.compare_x(Mode::Absolute),
            0xC0 => self.compare_y(Mode::Immediate),
            0xC4 => self.compare_y(Mode::Direct),
            0xCC => self.compare_y(Mode::Absolute),

            // Shifts and rotates (logic.rs)
            0x0A => self.shift_a(Shift::Asl),
            0x06 => self.shift_memory(Shift::Asl, Mode::Direct),
            0x16 => self.shift_memory(Shift::Asl, Mode::DirectX),
            0x0E => self.shift_memory(Shift::Asl, Mode::Absolute),
            0x1E => self.shift_memory(Shift::Asl, Mode::AbsoluteX),
            0x4A => self.shift_a(Shift::Lsr),
            0x46 => self.shift_memory(Shift::Lsr, Mode::Direct),
            0x56 => self.shift_memory(Shift::Lsr, Mode::DirectX),
            0x4E => self.shift_memory(Shift::Lsr, Mode::Absolute),
            0x5E => self.shift_memory(Shift::Lsr, Mode::AbsoluteX),
            0x2A => self.shift_a(Shift::Rol),
            0x26 => self.shift_memory(Shift::Rol, Mode::Direct),
            0x36 => self.shift_memory(Shift::Rol, Mode::DirectX),
            0x2E => self.shift_memory(Shift::Rol, Mode::Absolute),
            0x3E => self.shift_memory(Shift::Rol, Mode::AbsoluteX),
            0x6A => self.shift_a(Shift::Ror),
            0x66 => self.shift_memory(Shift::Ror, Mode::Direct),
            0x76 => self.shift_memory(Shift::Ror, Mode::DirectX),
            0x6E => self.shift_memory(Shift::Ror, Mode::Absolute),
            0x7E => self.shift_memory(Shift::Ror, Mode::AbsoluteX),

            // Bit tests (logic.rs)
            0x89 => self.bit(Mode::Immediate),
            0x24 => self.bit(Mode::Direct),
            0x2C => self.bit(Mode::Absolute),
            0x34 => self.bit(Mode::DirectX),
            0x3C => self.bit(Mode::AbsoluteX),
            0x04 => self.tsb(Mode::Direct),
            0x0C => self.tsb(Mode::Absolute),
            0x14 => self.trb(Mode::Direct),
            0x1C => self.trb(Mode::Absolute),

            // Interrupts and halts (interrupt.rs)
            0x00 => self.brk(),
            0x02 => self.cop(),
            0x40 => self.rti(),
            0xCB => self.wai(),
            0xDB => self.stp(),

            _ => return Err(Unimplemented { opcode, address }),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Program location: WRAM bank $7E, away from the data used by the tests.
    const PROGRAM: u32 = 0x7E_4000;

    /// Places `code` at PROGRAM, points PB:PC at it, and zeroes the clock.
    fn load(code: &[u8]) -> Machine {
        let mut m = Machine::new();
        for (i, &byte) in code.iter().enumerate() {
            m.bus.write(PROGRAM + i as u32, byte);
        }
        m.bus.clock = 0;
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x4000;
        m
    }

    /// Native mode. `acc_8bit` sets M, `index_8bit` sets X.
    fn native(m: &mut Machine, acc_8bit: bool, index_8bit: bool) {
        let r = &mut m.cpu.regs;
        r.flag_e = false;
        r.flag_m = acc_8bit;
        r.flag_x = index_8bit;
    }

    #[test]
    fn lda_immediate_8bit_loads_only_the_low_byte() {
        let mut m = load(&[0xA9, 0x42]);
        native(&mut m, true, true);
        m.cpu.regs.c = 0xBE00;
        m.step().expect("LDA #imm is implemented");
        assert_eq!(m.cpu.regs.c, 0xBE42);
        assert!(!m.cpu.regs.flag_z && !m.cpu.regs.flag_n);
    }

    #[test]
    fn lda_immediate_16bit_reads_two_bytes_and_costs_three_fetches() {
        let mut m = load(&[0xA9, 0x34, 0x12]);
        native(&mut m, false, true);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x1234);
        assert_eq!(m.clock(), 24);
    }

    #[test]
    fn emulation_mode_forces_the_accumulator_to_8_bits() {
        let mut m = load(&[0xA9, 0x42]);
        m.cpu.regs.c = 0x1100;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x1142);
        assert_eq!(m.clock(), 16);
    }

    #[test]
    fn sta_absolute_16bit_writes_two_bytes_little_endian() {
        let mut m = load(&[0x8D, 0x00, 0x01]); // STA $0100
        native(&mut m, false, true);
        m.cpu.regs.c = 0xBEEF;
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x00_0100), 0xEF);
        assert_eq!(m.bus.peek(0x00_0101), 0xBE);
    }

    #[test]
    fn lda_indirect_indexed_follows_the_pointer_in_the_data_bank() {
        let mut m = load(&[0xB1, 0x10]); // LDA ($10),Y
        native(&mut m, true, true);
        m.bus.write(0x00_0010, 0x00);
        m.bus.write(0x00_0011, 0x02); // pointer $0200
        m.cpu.regs.y = 0x0003;
        m.bus.write(0x00_0203, 0x5C);
        m.step().unwrap();
        assert_eq!(m.cpu.regs.a(), 0x5C);
    }

    #[test]
    fn adc_immediate_in_decimal_mode_adds_bcd() {
        let mut m = load(&[0xF8, 0x18, 0x69, 0x09]); // SED, CLC, ADC #$09
        native(&mut m, true, true);
        m.cpu.regs.c = 0x0019;
        for _ in 0..3 {
            m.step().unwrap();
        }
        assert_eq!(m.cpu.regs.a(), 0x28);
        assert!(!m.cpu.regs.flag_c);
    }

    #[test]
    fn inc_absolute_8bit_wraps_to_zero_and_sets_z() {
        let mut m = load(&[0xEE, 0x00, 0x01]); // INC $0100
        native(&mut m, true, true);
        m.bus.write(0x00_0100, 0xFF);
        m.step().unwrap();
        assert_eq!(m.bus.peek(0x00_0100), 0x00);
        assert!(m.cpu.regs.flag_z && !m.cpu.regs.flag_n);
    }

    #[test]
    fn tax_with_8bit_index_copies_only_the_low_byte() {
        let mut m = load(&[0xAA]);
        native(&mut m, false, true); // 16-bit A, 8-bit X
        m.cpu.regs.c = 0x1280;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.x, 0x0080);
        assert!(m.cpu.regs.flag_n && !m.cpu.regs.flag_z);
        assert_eq!(m.clock(), 16); // opcode fetch + one internal cycle
    }

    #[test]
    fn txa_into_16bit_accumulator_copies_full_x() {
        let mut m = load(&[0x8A]);
        native(&mut m, false, false);
        m.cpu.regs.x = 0x1234;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x1234);
    }

    #[test]
    fn xba_swaps_bytes_and_flags_follow_the_new_low_byte() {
        let mut m = load(&[0xEB]);
        native(&mut m, true, true);
        m.cpu.regs.c = 0x0080;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.c, 0x8000);
        assert!(m.cpu.regs.flag_z && !m.cpu.regs.flag_n);
    }

    #[test]
    fn rep_and_sep_change_accumulator_width() {
        let mut m = load(&[0xC2, 0x20, 0xE2, 0x20]); // REP #$20, SEP #$20
        native(&mut m, true, true);
        m.step().unwrap();
        assert!(!m.cpu.regs.flag_m);
        assert!(!m.cpu.regs.acc_is_8bit());
        m.step().unwrap();
        assert!(m.cpu.regs.flag_m);
    }

    #[test]
    fn xce_leaves_emulation_mode_and_carry_takes_old_e() {
        let mut m = load(&[0xFB]);
        m.step().unwrap();
        assert!(!m.cpu.regs.flag_e);
        assert!(m.cpu.regs.flag_c);
    }

    #[test]
    fn inx_with_8bit_index_wraps_within_a_byte() {
        let mut m = load(&[0xE8]);
        native(&mut m, true, true);
        m.cpu.regs.x = 0x00FF;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.x, 0);
        assert!(m.cpu.regs.flag_z);
    }

    #[test]
    fn unimplemented_opcode_reports_its_address() {
        let mut m = load(&[0x42]); // WDM: not implemented yet
        assert_eq!(
            m.step(),
            Err(Unimplemented {
                opcode: 0x42,
                address: PROGRAM,
            })
        );
    }
}
