//! Cartridge SRAM address decoding for LoROM boards.
//!
//! SRAM occupies banks $70-$7D and their mirrors $F0-$FD, lower half only
//! ($0000-$7FFF). Upper halves are ROM. Banks $7E and $7F are WRAM.
//!
//! ASSUMPTION: the bank index times $8000 is the SRAM offset, and smaller
//! SRAM mirrors within its own length.
//! ASSUMPTION: the $00-$3F:$6000-$7FFF mirror that some boards provide is not
//! modelled. Those addresses stay open bus.

pub fn is_sram_bank(bank: u8) -> bool {
    matches!(bank, 0x70..=0x7D | 0xF0..=0xFD)
}

/// Unbounded SRAM offset: bank index times $8000 plus offset. The caller
/// reduces it modulo the real SRAM size. Only call for addresses that pass
/// `is_sram_bank` and have offset < $8000.
pub fn sram_linear(bank: u8, offset: u16) -> u32 {
    u32::from(bank & 0x0F) * 0x8000 + u32::from(offset)
}

/// Index into the SRAM buffer, or None if this address is not SRAM.
pub fn sram_index(bank: u8, offset: u16, sram_len: usize) -> Option<usize> {
    if sram_len == 0 || !is_sram_bank(bank) || offset >= 0x8000 {
        return None;
    }
    Some(sram_linear(bank, offset) as usize % sram_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sram_banks_start_at_70() {
        assert_eq!(sram_index(0x70, 0x0000, 0x8000), Some(0));
        assert_eq!(sram_index(0x72, 0x0005, 0x20000), Some(0x10005));
    }

    #[test]
    fn f0_banks_mirror_70_to_7d() {
        assert_eq!(
            sram_index(0xF2, 0x0005, 0x20000),
            sram_index(0x72, 0x0005, 0x20000)
        );
    }

    #[test]
    fn upper_half_is_not_sram() {
        assert_eq!(sram_index(0x70, 0x8000, 0x8000), None);
        assert_eq!(sram_index(0x70, 0xFFFF, 0x8000), None);
    }

    #[test]
    fn other_banks_are_not_sram() {
        for bank in [0x00, 0x3F, 0x6F, 0x7E, 0x7F, 0x80, 0xEF, 0xFE, 0xFF] {
            assert_eq!(sram_index(bank, 0x0010, 0x8000), None, "bank {bank:#04X}");
        }
    }

    #[test]
    fn zero_length_sram_has_no_index() {
        assert_eq!(sram_index(0x70, 0x0000, 0), None);
    }

    #[test]
    fn small_sram_mirrors_within_its_size() {
        assert_eq!(sram_index(0x70, 0x0800, 0x800), Some(0));
        assert_eq!(sram_index(0x70, 0x07FF, 0x800), Some(0x7FF));
    }

    #[test]
    fn linear_offset_counts_32k_windows() {
        assert_eq!(sram_linear(0x70, 0x0000), 0);
        assert_eq!(sram_linear(0x71, 0x0001), 0x8001);
        assert_eq!(sram_linear(0xF2, 0x7FFF), 0x1_7FFF);
    }
}
