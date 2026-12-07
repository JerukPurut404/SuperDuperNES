//! LoROM address decoding and access timing.
//!
//! These are pure functions: a bank and offset go in, a region or a cycle
//! cost comes out. No state is involved, so they are easy to test exhaustively.
//!
//! Cycle costs are in master-clock ticks. The values below are my best
//! understanding of the hardware and need checking against a timing reference
//! before we rely on them for timing-sensitive code.

use super::sram;

/// Banks $00-$3F and $80-$BF hold the "system" areas (WRAM mirror, registers).
fn is_system_bank(bank: u8) -> bool {
    matches!(bank, 0x00..=0x3F | 0x80..=0xBF)
}

/// Where a CPU access lands on the SNES bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// Index into the 128 KB work RAM.
    Wram(u32),
    /// Index into cartridge ROM, before mirroring.
    Rom(u32),
    /// Unbounded cartridge SRAM offset. The bus reduces it modulo the real SRAM size.
    Sram(u32),
    /// Memory-mapped chips (PPU, APU, CPU registers). Not implemented yet.
    Io,
    /// Nothing answers here, so the bus returns open-bus data.
    OpenBus,
}

pub fn decode(bank: u8, offset: u16) -> Region {
    // $7E:0000-$7F:FFFF is the full 128 KB of WRAM.
    if bank == 0x7E || bank == 0x7F {
        return Region::Wram((u32::from(bank - 0x7E) << 16) | u32::from(offset));
    }
    // LoROM: each 32 KB ROM page is visible in the upper half of a bank.
    // Banks $80-$FF mirror $00-$7F.
    if offset >= 0x8000 {
        let page = u32::from(bank & 0x7F);
        return Region::Rom(page * 0x8000 + u32::from(offset - 0x8000));
    }
    // Cartridge RAM: banks $70-$7D and $F0-$FD, lower half only.
    if sram::is_sram_bank(bank) {
        return Region::Sram(sram::sram_linear(bank, offset));
    }
    if !is_system_bank(bank) {
        return Region::OpenBus;
    }
    match offset {
        0x0000..=0x1FFF => Region::Wram(u32::from(offset)), // low-RAM mirror
        0x2000..=0x5FFF => Region::Io,                      // PPU, APU, CPU regs
        _ => Region::OpenBus,                               // expansion area
    }
}

/// Master-clock cycles for one CPU access to this address.
pub fn access_cycles(bank: u8, offset: u16, fast_rom: bool) -> u64 {
    let sram_window = sram::is_sram_bank(bank) && offset < 0x8000;
    timing(bank, offset, fast_rom, sram_window)
}

/// Timing rules shared by every map. `sram_window` marks a cartridge-RAM
/// access, which costs 8 cycles even under FastROM. ASSUMPTION.
pub(super) fn timing(bank: u8, offset: u16, fast_rom: bool, sram_window: bool) -> u64 {
    if bank == 0x7E || bank == 0x7F {
        return 8;
    }
    if sram_window {
        return 8;
    }
    if is_system_bank(bank) {
        match offset {
            0x0000..=0x1FFF => 8,  // WRAM mirror
            0x2000..=0x3FFF => 6,  // PPU registers
            0x4000..=0x41FF => 12, // joypad serial registers (the only 12-cycle area)
            0x4200..=0x5FFF => 6,  // CPU registers and DMA
            0x6000..=0x7FFF => 8,  // expansion area
            0x8000..=0xFFFF => rom_cycles(bank, fast_rom),
        }
    } else {
        rom_cycles(bank, fast_rom)
    }
}

/// Only banks $80-$FF can use the fast ROM timing (controlled by MEMSEL, $420D).
fn rom_cycles(bank: u8, fast_rom: bool) -> u64 {
    if fast_rom && bank >= 0x80 {
        6
    } else {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_wram_aliases() {
        assert_eq!(decode(0x00, 0x0000), Region::Wram(0));
        assert_eq!(decode(0x80, 0x1FFF), Region::Wram(0x1FFF));
        assert_eq!(decode(0x7E, 0x0000), Region::Wram(0));
        assert_eq!(decode(0x7F, 0xFFFF), Region::Wram(0x1FFFF));
    }

    #[test]
    fn decodes_io_open_bus_and_rom() {
        assert_eq!(decode(0x00, 0x2100), Region::Io);
        assert_eq!(decode(0x00, 0x6000), Region::OpenBus);
        assert_eq!(decode(0x40, 0x8000), Region::Rom(0x20_0000));
        assert_eq!(decode(0xC1, 0xFFFF), Region::Rom(0x20_FFFF));
    }

    #[test]
    fn cartridge_ram_decodes_to_sram_region() {
        assert_eq!(decode(0x70, 0x0000), Region::Sram(0));
        assert_eq!(decode(0x7D, 0x7FFF), Region::Sram(0x6_FFFF));
        assert_eq!(decode(0xF1, 0x0010), Region::Sram(0x8010));
        // Upper half of a $70 bank is still ROM.
        assert_eq!(decode(0x70, 0x8000), Region::Rom(0x38_0000));
    }

    #[test]
    fn access_costs_by_region() {
        assert_eq!(access_cycles(0x00, 0x0000, false), 8);
        assert_eq!(access_cycles(0x00, 0x2100, false), 6);
        assert_eq!(access_cycles(0x00, 0x4016, false), 12);
        assert_eq!(access_cycles(0x00, 0x4210, false), 6);
        assert_eq!(access_cycles(0x00, 0x6000, false), 8);
        assert_eq!(access_cycles(0x7E, 0x1234, false), 8);
        assert_eq!(access_cycles(0x00, 0x2180, true), 6);
    }

    #[test]
    fn rom_is_fast_only_in_upper_banks() {
        assert_eq!(access_cycles(0x80, 0x8000, false), 8);
        assert_eq!(access_cycles(0x80, 0x8000, true), 6);
        assert_eq!(access_cycles(0x00, 0x8000, true), 8);
        assert_eq!(access_cycles(0xC0, 0x0000, true), 6);
    }

    #[test]
    fn cartridge_ram_is_slow_even_with_fastrom() {
        assert_eq!(access_cycles(0xF0, 0x0000, true), 8);
        assert_eq!(access_cycles(0x70, 0x7FFF, true), 8);
        assert_eq!(access_cycles(0xF0, 0x8000, true), 6); // ROM half stays fast
    }
}
