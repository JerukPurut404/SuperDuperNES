//! HiROM address decoding and access timing.
//!
//! ASSUMPTION (layout, from the usual HiROM convention; not yet checked
//! against a reference in this repo):
//!   - Banks $C0-$FF are ROM, 64 KB each. Bank $C0 starts at file offset 0.
//!   - Banks $40-$7D are ROM too, as full 64 KB banks, using the same mapping.
//!   - The upper half ($8000-$FFFF) of banks $00-$3F and $80-$BF is ROM,
//!     mapped to the same 64 KB windows (bank & $3F).
//!   - Cartridge SRAM is in the lower half ($6000-$7FFF) of banks $20-$3F and
//!     $A0-$BF, 8 KB per bank.
//!   - ROM past the end of the image mirrors back to the start (see `Bus`).
//!
//! As with `lorom`, these are pure functions with no state.

use super::lorom::{self, Region};

/// ROM index for a bank and offset under HiROM: 64 KB per bank, bank & $3F.
fn rom_index(bank: u8, offset: u16) -> u32 {
    (u32::from(bank & 0x3F) << 16) | u32::from(offset)
}

/// Cartridge SRAM window: banks $20-$3F and $A0-$BF, offsets $6000-$7FFF.
fn is_sram_window(bank: u8, offset: u16) -> bool {
    matches!(bank, 0x20..=0x3F | 0xA0..=0xBF) && (0x6000..=0x7FFF).contains(&offset)
}

pub fn decode(bank: u8, offset: u16) -> Region {
    // $7E:0000-$7F:FFFF is the full 128 KB of WRAM.
    if bank == 0x7E || bank == 0x7F {
        return Region::Wram((u32::from(bank - 0x7E) << 16) | u32::from(offset));
    }
    // Banks $40-$7D and $C0-$FF are ROM across the whole bank.
    if matches!(bank, 0x40..=0x7D | 0xC0..=0xFF) {
        return Region::Rom(rom_index(bank, offset));
    }
    // Banks $00-$3F and $80-$BF: the upper half is ROM.
    if offset >= 0x8000 {
        return Region::Rom(rom_index(bank, offset));
    }
    if is_sram_window(bank, offset) {
        let linear = u32::from(bank & 0x1F) * 0x2000 + u32::from(offset - 0x6000);
        return Region::Sram(linear);
    }
    match offset {
        0x0000..=0x1FFF => Region::Wram(u32::from(offset)), // low-RAM mirror
        0x2000..=0x5FFF => Region::Io,                      // PPU, APU, CPU regs
        _ => Region::OpenBus,                               // unused lower half
    }
}

/// Master-clock cycles for one CPU access under HiROM rules.
/// HiROM has no separate SRAM timing rule: its SRAM window sits in the system
/// banks' $6000-$7FFF range, which already costs 8 cycles.
pub fn access_cycles(bank: u8, offset: u16, fast_rom: bool) -> u64 {
    lorom::timing(bank, offset, fast_rom, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_c0_to_ff_as_linear_rom() {
        assert_eq!(decode(0xC0, 0x0000), Region::Rom(0x0000));
        assert_eq!(decode(0xC1, 0x8000), Region::Rom(0x1_8000));
        assert_eq!(decode(0xFF, 0xFFFF), Region::Rom(0x3F_FFFF));
    }

    #[test]
    fn decodes_banks_40_to_7d_as_full_rom() {
        assert_eq!(decode(0x40, 0x0100), Region::Rom(0x0100));
        assert_eq!(decode(0x70, 0x6000), Region::Rom(0x30_6000));
        assert_eq!(decode(0x7D, 0x6000), Region::Rom(0x3D_6000));
    }

    #[test]
    fn decodes_upper_halves_of_low_banks() {
        assert_eq!(decode(0x00, 0x8000), Region::Rom(0x8000));
        assert_eq!(decode(0x81, 0xFFFF), Region::Rom(0x1_FFFF));
        assert_eq!(decode(0x3F, 0xFFFF), Region::Rom(0x3F_FFFF));
    }

    #[test]
    fn decodes_wram_io_and_open_bus_in_system_banks() {
        assert_eq!(decode(0x00, 0x0010), Region::Wram(0x10));
        assert_eq!(decode(0x7E, 0x0001), Region::Wram(1));
        assert_eq!(decode(0x00, 0x2100), Region::Io);
        assert_eq!(decode(0x00, 0x6000), Region::OpenBus);
    }

    #[test]
    fn decodes_sram_window_in_20_3f_and_a0_bf() {
        assert_eq!(decode(0x20, 0x6000), Region::Sram(0));
        assert_eq!(decode(0x3F, 0x7FFF), Region::Sram(0x3_FFFF));
        assert_eq!(decode(0xA0, 0x6000), Region::Sram(0));
    }

    #[test]
    fn access_costs_follow_the_rom_rules() {
        assert_eq!(access_cycles(0xC0, 0x8000, false), 8);
        assert_eq!(access_cycles(0xC0, 0x8000, true), 6);
        assert_eq!(access_cycles(0xF0, 0x0000, true), 6);
        assert_eq!(access_cycles(0x70, 0x0000, true), 8);
        assert_eq!(access_cycles(0x20, 0x6000, true), 8);
        assert_eq!(access_cycles(0x00, 0x2100, false), 6);
    }
}
