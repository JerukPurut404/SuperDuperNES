//! 65C816 addressing modes: operand bytes in, 24-bit effective address out.
//!
//! Functions take `Registers` by value (it is `Copy`). Modes that read a
//! pointer from memory also take `&mut Machine`, because every pointer byte
//! is a costed bus access.
//!
//! Rust note: copy the registers before passing the machine:
//!     let regs = m.cpu.regs;
//!     direct_indirect(&mut m, regs, d);
//! Writing `direct_indirect(&mut m, m.cpu.regs, d)` does not compile. The
//! mutable borrow of `m` is already active when `m.cpu.regs` is read.

use crate::cpu::registers::Registers;
use crate::machine::Machine;

const ADDR_MASK: u32 = 0x00FF_FFFF;

/// A resolved memory operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Full 24-bit address.
    pub addr: u32,
    /// True when an indexed sum crossed a 256-byte page. Some reads cost one extra cycle.
    pub page_crossed: bool,
}

fn plain(addr: u32) -> Target {
    Target {
        addr,
        page_crossed: false,
    }
}

fn bank_addr(bank: u8, offset: u16) -> u32 {
    (u32::from(bank) << 16) | u32::from(offset)
}

/// Adds an index to a 24-bit base, wrapping at the top of the 24-bit space.
fn index24(base: u32, index: u16) -> Target {
    let addr = base.wrapping_add(u32::from(index)) & ADDR_MASK;
    Target {
        addr,
        page_crossed: ((base ^ addr) & 0x00FF_FF00) != 0,
    }
}

/// Direct-page base: DP + d, wrapping within bank 0.
fn direct_offset(regs: &Registers, d: u8) -> u16 {
    regs.dp.wrapping_add(u16::from(d))
}

/// Direct-page index: DP + d + index.
/// Wrap rule: in emulation mode with DL = 0 the index wraps inside the page.
/// Otherwise the sum wraps at the bottom of bank 0.
fn direct_index_offset(regs: &Registers, d: u8, index: u16) -> u16 {
    let sum = u16::from(d).wrapping_add(index);
    if regs.flag_e && (regs.dp & 0x00FF) == 0 {
        regs.dp | (sum & 0x00FF)
    } else {
        regs.dp.wrapping_add(sum)
    }
}

/// Address of the byte after `addr` when reading a direct-page pointer.
/// Emulation mode with DL = 0 keeps the high byte inside the page.
fn direct_next(regs: &Registers, addr: u16) -> u16 {
    if regs.flag_e && (regs.dp & 0x00FF) == 0 {
        (addr & 0xFF00) | (addr.wrapping_add(1) & 0x00FF)
    } else {
        addr.wrapping_add(1)
    }
}

/// Reads a little-endian 16-bit value from two explicit addresses.
fn read_pointer(m: &mut Machine, lo_addr: u32, hi_addr: u32) -> u16 {
    let lo = m.read(lo_addr);
    let hi = m.read(hi_addr);
    u16::from_le_bytes([lo, hi])
}

/// Reads a 24-bit pointer from three explicit addresses.
fn read_long_pointer(m: &mut Machine, a0: u32, a1: u32, a2: u32) -> u32 {
    let lo = m.read(a0);
    let mid = m.read(a1);
    let hi = m.read(a2);
    u32::from(lo) | (u32::from(mid) << 8) | (u32::from(hi) << 16)
}

/// 16-bit pointer in `bank`; the high byte wraps inside that bank.
fn read_bank_pointer(m: &mut Machine, bank: u8, addr: u16) -> u16 {
    read_pointer(
        m,
        bank_addr(bank, addr),
        bank_addr(bank, addr.wrapping_add(1)),
    )
}

/// 16-bit pointer in direct page, using the direct-page wrap rule.
fn read_direct_pointer(m: &mut Machine, regs: &Registers, addr: u16) -> u16 {
    read_pointer(m, u32::from(addr), u32::from(direct_next(regs, addr)))
}

/// 24-bit pointer in direct page, using the direct-page wrap rule.
fn read_direct_long_pointer(m: &mut Machine, regs: &Registers, addr: u16) -> u32 {
    let a1 = addr;
    let a2 = direct_next(regs, a1);
    let a3 = direct_next(regs, a2);
    read_long_pointer(m, u32::from(a1), u32::from(a2), u32::from(a3))
}

// ---- Direct page ----

/// dp: direct page + d.
pub fn direct(regs: Registers, d: u8) -> Target {
    plain(u32::from(direct_offset(&regs, d)))
}

/// dp,X
pub fn direct_x(regs: Registers, d: u8) -> Target {
    plain(u32::from(direct_index_offset(&regs, d, regs.x)))
}

/// dp,Y
pub fn direct_y(regs: Registers, d: u8) -> Target {
    plain(u32::from(direct_index_offset(&regs, d, regs.y)))
}

/// (dp): pointer in direct page, combined with the data bank.
pub fn direct_indirect(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = direct_offset(&regs, d);
    let ptr = read_direct_pointer(m, &regs, at);
    plain(bank_addr(regs.db, ptr))
}

/// (dp,X): pointer at dp + d + X, combined with the data bank.
pub fn direct_indexed_indirect_x(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = direct_index_offset(&regs, d, regs.x);
    let ptr = read_direct_pointer(m, &regs, at);
    plain(bank_addr(regs.db, ptr))
}

/// (dp),Y: pointer at dp + d, combined with the data bank, plus Y.
pub fn direct_indirect_indexed_y(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = direct_offset(&regs, d);
    let ptr = read_direct_pointer(m, &regs, at);
    index24(bank_addr(regs.db, ptr), regs.y)
}

/// [dp]: 24-bit pointer in direct page.
pub fn direct_indirect_long(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = direct_offset(&regs, d);
    plain(read_direct_long_pointer(m, &regs, at))
}

/// [dp],Y: 24-bit pointer in direct page, plus Y.
pub fn direct_indirect_long_indexed_y(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = direct_offset(&regs, d);
    let base = read_direct_long_pointer(m, &regs, at);
    index24(base, regs.y)
}

// ---- Absolute ----

/// abs: data bank + 16-bit address.
pub fn absolute(regs: Registers, addr: u16) -> Target {
    plain(bank_addr(regs.db, addr))
}

/// abs,X
pub fn absolute_x(regs: Registers, addr: u16) -> Target {
    index24(bank_addr(regs.db, addr), regs.x)
}

/// abs,Y
pub fn absolute_y(regs: Registers, addr: u16) -> Target {
    index24(bank_addr(regs.db, addr), regs.y)
}

/// long: full 24-bit address from the instruction.
pub fn absolute_long(addr: u32) -> Target {
    plain(addr & ADDR_MASK)
}

/// long,X
pub fn absolute_long_x(regs: Registers, addr: u32) -> Target {
    index24(addr & ADDR_MASK, regs.x)
}

// ---- Stack relative ----

/// d,S: stack pointer + d, in bank 0.
pub fn stack_relative(regs: Registers, d: u8) -> Target {
    plain(u32::from(regs.sp.wrapping_add(u16::from(d))))
}

/// (d,S),Y: pointer on the stack, combined with the data bank, plus Y.
pub fn stack_relative_indirect_indexed_y(m: &mut Machine, regs: Registers, d: u8) -> Target {
    let at = regs.sp.wrapping_add(u16::from(d));
    let ptr = read_bank_pointer(m, 0, at);
    index24(bank_addr(regs.db, ptr), regs.y)
}

// ---- Jump-only indirect modes ----

/// (abs): JMP. Pointer in bank 0; target in the program bank.
pub fn absolute_indirect(m: &mut Machine, regs: Registers, addr: u16) -> Target {
    let ptr = read_bank_pointer(m, 0, addr);
    plain(bank_addr(regs.pb, ptr))
}

/// (abs,X): JMP and JSR. Pointer and target both in the program bank.
pub fn absolute_indexed_indirect(m: &mut Machine, regs: Registers, addr: u16) -> Target {
    let at = addr.wrapping_add(regs.x);
    let ptr = read_bank_pointer(m, regs.pb, at);
    plain(bank_addr(regs.pb, ptr))
}

/// [abs]: JML. 24-bit pointer in bank 0.
pub fn absolute_indirect_long(m: &mut Machine, addr: u16) -> Target {
    let a0 = bank_addr(0, addr);
    let a1 = bank_addr(0, addr.wrapping_add(1));
    let a2 = bank_addr(0, addr.wrapping_add(2));
    plain(read_long_pointer(m, a0, a1, a2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_page_wraps_at_bank_zero_edge() {
        let mut regs = Registers::power_on();
        regs.dp = 0xFF80;
        assert_eq!(direct(regs, 0x80).addr, 0x0000);
    }

    #[test]
    fn emulation_index_wraps_inside_page_when_dl_is_zero() {
        let mut regs = Registers::power_on(); // emulation mode
        regs.dp = 0x0200;
        regs.x = 0xF0;
        // Without the page rule this would be $0310.
        assert_eq!(direct_x(regs, 0x20).addr, 0x0210);
    }

    #[test]
    fn native_index_crosses_the_page() {
        let mut regs = Registers::power_on();
        regs.flag_e = false;
        regs.flag_x = false;
        regs.dp = 0x0200;
        regs.x = 0x00F0;
        assert_eq!(direct_x(regs, 0x20).addr, 0x0310);
    }

    #[test]
    fn nonzero_dl_disables_the_emulation_page_rule() {
        let mut regs = Registers::power_on();
        regs.dp = 0x0201;
        regs.x = 0xF0;
        assert_eq!(direct_x(regs, 0x20).addr, 0x0311);
    }

    #[test]
    fn indexed_absolute_reports_page_crossing() {
        let mut regs = Registers::power_on();
        regs.db = 0x00;
        regs.x = 0x01;
        let crossed = absolute_x(regs, 0x12FF);
        assert_eq!(crossed.addr, 0x001300);
        assert!(crossed.page_crossed);

        let same_page = absolute_x(regs, 0x1200);
        assert!(!same_page.page_crossed);
    }

    #[test]
    fn long_indexed_address_wraps_at_24_bits() {
        let regs = Registers::power_on();
        let mut wrapping = regs;
        wrapping.x = 0x0002;
        assert_eq!(absolute_long_x(wrapping, 0xFF_FFFF).addr, 0x000001);
    }

    #[test]
    fn stack_relative_stays_in_bank_zero() {
        let regs = Registers::power_on(); // SP = $01FF
        assert_eq!(stack_relative(regs, 0x05).addr, 0x0204);
    }

    #[test]
    fn indirect_indexed_y_uses_data_bank_and_costs_two_reads() {
        let mut m = Machine::new();
        m.write(0x000010, 0x34); // pointer at $10 = $1234
        m.write(0x000011, 0x12);
        m.cpu.regs.db = 0x7E;
        m.cpu.regs.y = 0x0001;
        let regs = m.cpu.regs;

        let before = m.clock();
        let t = direct_indirect_indexed_y(&mut m, regs, 0x10);
        assert_eq!(t.addr, 0x7E1235);
        assert_eq!(m.clock() - before, 16);
    }

    #[test]
    fn emulation_pointer_high_byte_stays_in_page() {
        let mut m = Machine::new();
        // Pointer starts at $00FF. Its high byte must come from $0000, not $0100.
        m.write(0x0000FF, 0x56);
        m.write(0x000000, 0x78);
        m.write(0x000100, 0x99);
        let regs = m.cpu.regs; // emulation mode, DP = $0000, DB = $00
        let t = direct_indirect(&mut m, regs, 0xFF);
        assert_eq!(t.addr, 0x007856);
    }
}
