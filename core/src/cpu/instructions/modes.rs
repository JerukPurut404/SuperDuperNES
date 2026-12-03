//! Addressing modes: how an instruction finds its operand.
//!
//! Each `Mode` fetches the operand bytes that follow the opcode, asks
//! `cpu/addressing.rs` for the effective address, and reads or writes through
//! the costed bus. `Immediate` has no address, so its value comes straight from
//! the instruction stream.

use crate::cpu::addressing::{self, Target};
use crate::machine::Machine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Operand is the next byte or two in the instruction stream. Its width comes from M or X.
    Immediate,
    Direct,
    DirectX,
    DirectY,
    DirectIndirect,
    DirectIndexedIndirectX,
    DirectIndirectIndexedY,
    DirectIndirectLong,
    DirectIndirectLongIndexedY,
    Absolute,
    AbsoluteX,
    AbsoluteY,
    AbsoluteLong,
    AbsoluteLongX,
    StackRelative,
    StackRelativeIndirectIndexedY,
}

impl Machine {
    /// Fetches the operand bytes and returns the effective address.
    ///
    /// Must not be called with `Mode::Immediate`. Immediate operands have no address.
    ///
    /// Each indirect arm copies `regs` before the call. The mode function
    /// needs `&mut Machine` to read pointers, so it cannot also borrow
    /// `self.cpu.regs`. Copying the small Copy struct avoids that conflict.
    pub(super) fn effective(&mut self, mode: Mode) -> Target {
        match mode {
            Mode::Immediate => unreachable!("immediate operands have no address"),
            Mode::Direct => {
                let d = self.fetch8();
                addressing::direct(self.cpu.regs, d)
            }
            Mode::DirectX => {
                let d = self.fetch8();
                addressing::direct_x(self.cpu.regs, d)
            }
            Mode::DirectY => {
                let d = self.fetch8();
                addressing::direct_y(self.cpu.regs, d)
            }
            Mode::DirectIndirect => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::direct_indirect(self, regs, d)
            }
            Mode::DirectIndexedIndirectX => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::direct_indexed_indirect_x(self, regs, d)
            }
            Mode::DirectIndirectIndexedY => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::direct_indirect_indexed_y(self, regs, d)
            }
            Mode::DirectIndirectLong => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::direct_indirect_long(self, regs, d)
            }
            Mode::DirectIndirectLongIndexedY => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::direct_indirect_long_indexed_y(self, regs, d)
            }
            Mode::Absolute => {
                let a = self.fetch16();
                addressing::absolute(self.cpu.regs, a)
            }
            Mode::AbsoluteX => {
                let a = self.fetch16();
                addressing::absolute_x(self.cpu.regs, a)
            }
            Mode::AbsoluteY => {
                let a = self.fetch16();
                addressing::absolute_y(self.cpu.regs, a)
            }
            Mode::AbsoluteLong => {
                let a = self.fetch24();
                addressing::absolute_long(a)
            }
            Mode::AbsoluteLongX => {
                let a = self.fetch24();
                addressing::absolute_long_x(self.cpu.regs, a)
            }
            Mode::StackRelative => {
                let d = self.fetch8();
                addressing::stack_relative(self.cpu.regs, d)
            }
            Mode::StackRelativeIndirectIndexedY => {
                let d = self.fetch8();
                let regs = self.cpu.regs;
                addressing::stack_relative_indirect_indexed_y(self, regs, d)
            }
        }
    }

    /// Reads an operand value of the given width. Immediate values come from the stream.
    pub(super) fn read_operand(&mut self, mode: Mode, wide: bool) -> u16 {
        if mode == Mode::Immediate {
            return self.read_immediate(wide);
        }
        let target = self.effective(mode);
        // ASSUMPTION: an indexed read that crosses a page costs one extra internal
        // cycle, as on the 6502. Verify against the timing reference.
        if target.page_crossed {
            self.internal_cycle();
        }
        self.read_at(target.addr, wide)
    }

    /// Writes an operand value of the given width to a memory mode.
    pub(super) fn write_operand(&mut self, mode: Mode, wide: bool, value: u16) {
        let target = self.effective(mode);
        self.write_at(target.addr, wide, value);
    }

    /// Reads one byte from the instruction stream, or two when `wide`.
    pub(super) fn read_immediate(&mut self, wide: bool) -> u16 {
        if wide {
            self.fetch16()
        } else {
            u16::from(self.fetch8())
        }
    }

    /// Costed read of one byte, or two little-endian bytes when `wide`.
    pub(super) fn read_at(&mut self, addr: u32, wide: bool) -> u16 {
        if wide {
            self.read16(addr)
        } else {
            u16::from(self.read(addr))
        }
    }

    /// Costed write of one byte, or two little-endian bytes when `wide`.
    /// In 8-bit mode the high bits of `value` are dropped (intentional truncation).
    pub(super) fn write_at(&mut self, addr: u32, wide: bool, value: u16) {
        if wide {
            self.write16(addr, value);
        } else {
            self.write(addr, value as u8);
        }
    }
}
