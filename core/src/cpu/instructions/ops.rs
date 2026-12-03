//! Operation bodies for milestone 3a. Each method is one instruction or one
//! family of instructions. `mod.rs` chooses the addressing mode.
//!
//! Width rules, in one place:
//! - Accumulator operations are 8-bit when M is set or in emulation mode.
//! - Index operations are 8-bit when X is set or in emulation mode.
//! - Transfers store at the destination's width. Flags follow the stored value.
//! - Stack pointer, direct page, and C-to-D transfers are always 16-bit.
//!
//! ASSUMPTION (all implied operations): each costs one internal cycle after the
//! opcode fetch. Read-modify-write memory operations cost one internal cycle
//! between the read and the write. Both recalled; verify against the timing reference.

use super::modes::Mode;
use crate::cpu::arithmetic::{adc, sbc};
use crate::cpu::registers::Registers;
use crate::machine::Machine;

impl Machine {
    // ---- width helpers ------------------------------------------------------

    fn acc_wide(&self) -> bool {
        !self.cpu.regs.acc_is_8bit()
    }

    fn index_wide(&self) -> bool {
        !self.cpu.regs.index_is_8bit()
    }

    /// Accumulator value at the given width. 8-bit reads never include B.
    fn accumulator(&self, wide: bool) -> u16 {
        if wide {
            self.cpu.regs.c
        } else {
            u16::from(self.cpu.regs.a())
        }
    }

    /// Writes the accumulator at its width and sets N/Z. In 8-bit mode only
    /// the low byte changes; B is preserved.
    fn write_accumulator(&mut self, value: u16) {
        let wide = self.acc_wide();
        if wide {
            self.cpu.regs.c = value;
        } else {
            self.cpu.regs.set_a8(value as u8);
        }
        set_nz(&mut self.cpu.regs, value, wide);
    }

    /// Writes X or Y at the index width and sets N/Z. `set_x` and `set_y`
    /// drop the high byte in 8-bit index mode.
    fn write_index(&mut self, to_x: bool, value: u16) {
        let wide = self.index_wide();
        if to_x {
            self.cpu.regs.set_x(value);
        } else {
            self.cpu.regs.set_y(value);
        }
        set_nz(&mut self.cpu.regs, value, wide);
    }

    // ---- loads and stores ---------------------------------------------------

    pub(super) fn load_a(&mut self, mode: Mode) {
        let wide = self.acc_wide();
        let value = self.read_operand(mode, wide);
        self.write_accumulator(value);
    }

    pub(super) fn load_x(&mut self, mode: Mode) {
        let wide = self.index_wide();
        let value = self.read_operand(mode, wide);
        self.write_index(true, value);
    }

    pub(super) fn load_y(&mut self, mode: Mode) {
        let wide = self.index_wide();
        let value = self.read_operand(mode, wide);
        self.write_index(false, value);
    }

    pub(super) fn store_a(&mut self, mode: Mode) {
        let wide = self.acc_wide();
        let value = self.accumulator(wide);
        self.write_operand(mode, wide, value);
    }

    pub(super) fn store_x(&mut self, mode: Mode) {
        let wide = self.index_wide();
        let value = self.cpu.regs.x;
        self.write_operand(mode, wide, value);
    }

    pub(super) fn store_y(&mut self, mode: Mode) {
        let wide = self.index_wide();
        let value = self.cpu.regs.y;
        self.write_operand(mode, wide, value);
    }

    /// STZ writes zero at the accumulator width.
    pub(super) fn store_zero(&mut self, mode: Mode) {
        let wide = self.acc_wide();
        self.write_operand(mode, wide, 0);
    }

    // ---- arithmetic ---------------------------------------------------------

    /// ADC. The operand width matches the accumulator; `adc` handles the flags.
    pub(super) fn add_with_carry(&mut self, mode: Mode) {
        let wide = self.acc_wide();
        let operand = self.read_operand(mode, wide);
        adc(&mut self.cpu.regs, operand);
    }

    pub(super) fn subtract_with_carry(&mut self, mode: Mode) {
        let wide = self.acc_wide();
        let operand = self.read_operand(mode, wide);
        sbc(&mut self.cpu.regs, operand);
    }

    /// INC and DEC on the accumulator. `delta` is +1 or -1.
    pub(super) fn step_accumulator(&mut self, delta: i8) {
        self.internal_cycle();
        let wide = self.acc_wide();
        let result = bump(self.accumulator(wide), delta, wide);
        self.write_accumulator(result);
    }

    /// INC and DEC on memory. Width follows M. This is a read-modify-write.
    pub(super) fn step_memory(&mut self, mode: Mode, delta: i8) {
        let wide = self.acc_wide();
        let target = self.effective(mode);
        let value = self.read_at(target.addr, wide);
        self.internal_cycle();
        let result = bump(value, delta, wide);
        set_nz(&mut self.cpu.regs, result, wide);
        self.write_at(target.addr, wide, result);
    }

    pub(super) fn step_x(&mut self, delta: i8) {
        self.internal_cycle();
        let wide = self.index_wide();
        let result = bump(self.cpu.regs.x, delta, wide);
        self.write_index(true, result);
    }

    pub(super) fn step_y(&mut self, delta: i8) {
        self.internal_cycle();
        let wide = self.index_wide();
        let result = bump(self.cpu.regs.y, delta, wide);
        self.write_index(false, result);
    }

    // ---- transfers ----------------------------------------------------------

    /// TAX. Uses full C; `write_index` drops B when the index is 8-bit.
    pub(super) fn tax(&mut self) {
        self.internal_cycle();
        let c = self.cpu.regs.c;
        self.write_index(true, c);
    }

    pub(super) fn tay(&mut self) {
        self.internal_cycle();
        let c = self.cpu.regs.c;
        self.write_index(false, c);
    }

    pub(super) fn txa(&mut self) {
        self.internal_cycle();
        let x = self.cpu.regs.x;
        self.write_accumulator(x);
    }

    pub(super) fn tya(&mut self) {
        self.internal_cycle();
        let y = self.cpu.regs.y;
        self.write_accumulator(y);
    }

    pub(super) fn txy(&mut self) {
        self.internal_cycle();
        let x = self.cpu.regs.x;
        self.write_index(false, x);
    }

    pub(super) fn tyx(&mut self) {
        self.internal_cycle();
        let y = self.cpu.regs.y;
        self.write_index(true, y);
    }

    pub(super) fn tsx(&mut self) {
        self.internal_cycle();
        let sp = self.cpu.regs.sp;
        self.write_index(true, sp);
    }

    /// TXS sets no flags. `set_sp` forces the high byte to $01 in emulation mode.
    pub(super) fn txs(&mut self) {
        self.internal_cycle();
        let x = self.cpu.regs.x;
        self.cpu.regs.set_sp(x);
    }

    /// TCD: always 16-bit, flags from the 16-bit result.
    pub(super) fn tcd(&mut self) {
        self.internal_cycle();
        let c = self.cpu.regs.c;
        self.cpu.regs.dp = c;
        self.cpu.regs.set_nz16(c);
    }

    pub(super) fn tdc(&mut self) {
        self.internal_cycle();
        let dp = self.cpu.regs.dp;
        self.cpu.regs.c = dp;
        self.cpu.regs.set_nz16(dp);
    }

    /// TCS sets no flags.
    pub(super) fn tcs(&mut self) {
        self.internal_cycle();
        let c = self.cpu.regs.c;
        self.cpu.regs.set_sp(c);
    }

    pub(super) fn tsc(&mut self) {
        self.internal_cycle();
        let sp = self.cpu.regs.sp;
        self.cpu.regs.c = sp;
        self.cpu.regs.set_nz16(sp);
    }

    /// XBA swaps A and B. Flags come from the new low byte (A), always 8-bit.
    pub(super) fn xba(&mut self) {
        self.internal_cycle();
        let swapped = self.cpu.regs.c.swap_bytes();
        self.cpu.regs.c = swapped;
        self.cpu.regs.set_nz8(swapped as u8);
    }

    // ---- flags and width control -------------------------------------------

    /// Sets or clears the bits in `mask` in P. Goes through `set_p`, so the
    /// emulation-mode locks on M and X apply.
    pub(super) fn change_flags(&mut self, mask: u8, set: bool) {
        self.internal_cycle();
        let p = self.cpu.regs.get_p();
        let new_p = if set { p | mask } else { p & !mask };
        self.cpu.regs.set_p(new_p);
    }

    /// REP #imm: clear the bits in the operand.
    pub(super) fn rep(&mut self) {
        let mask = self.fetch8();
        self.change_flags(mask, false);
    }

    /// SEP #imm: set the bits in the operand.
    pub(super) fn sep(&mut self) {
        let mask = self.fetch8();
        self.change_flags(mask, true);
    }

    pub(super) fn xce(&mut self) {
        self.internal_cycle();
        self.cpu.regs.exchange_carry_emulation();
    }
}

/// Sets N and Z from `value` at the given width.
fn set_nz(regs: &mut Registers, value: u16, wide: bool) {
    if wide {
        regs.set_nz16(value);
    } else {
        regs.set_nz8(value as u8);
    }
}

/// Adds `delta` (+1 or -1) at the given width. The result wraps inside that width.
fn bump(value: u16, delta: i8, wide: bool) -> u16 {
    if wide {
        value.wrapping_add_signed(i16::from(delta))
    } else {
        u16::from((value as u8).wrapping_add_signed(delta))
    }
}
