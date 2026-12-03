//! LoROM cartridge header parsing.
//!
//! The header is 64 bytes at ROM offset $7FC0, which is CPU address $00:FFC0
//! under LoROM. Bus::load_rom strips any copier header first, so the slice
//! given to these functions must start at the first byte of the stripped ROM.
//!
//! Layout, relative to $7FC0 (ASSUMPTION: from the usual cartridge header
//! convention, not yet checked against a reference):
//!   $00-$14  title (21 bytes)
//!   $15      map mode
//!   $16      chipset
//!   $17      ROM size, log2 of KB
//!   $18      SRAM size, log2 of KB (0 = none)
//!   $1C-$1D  checksum complement (little-endian)
//!   $1E-$1F  checksum (little-endian)
//!   $3C-$3D  reset vector (CPU address $00:FFFC)
//!
//! Validation (ASSUMPTION): complement XOR checksum must be $FFFF, and map
//! mode bit 0 must be clear (bit 0 set marks a HiROM-style board). The full
//! ROM checksum is not computed. HiROM detection comes with HiROM support.

pub const LOROM_HEADER_OFFSET: usize = 0x7FC0;
pub const HEADER_LEN: usize = 0x40;

/// Largest SRAM size code accepted: 2^7 KB = 128 KB.
/// ASSUMPTION: larger codes are treated as "no SRAM" rather than trusted.
const MAX_SRAM_CODE: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartHeader {
    pub title: [u8; 21],
    pub map_mode: u8,
    pub chipset: u8,
    pub rom_size_bytes: u32,
    pub sram_size_bytes: usize,
    pub fast_rom: bool,
    pub reset_vector: u16,
}

/// Parses a 64-byte header block that starts at $00:FFC0 (or at $7FC0 of the ROM).
pub fn parse_block(block: &[u8]) -> Option<CartHeader> {
    if block.len() < HEADER_LEN {
        return None;
    }
    let complement = u16::from_le_bytes([block[0x1C], block[0x1D]]);
    let checksum = u16::from_le_bytes([block[0x1E], block[0x1F]]);
    if complement ^ checksum != 0xFFFF {
        return None;
    }
    let map_mode = block[0x15];
    if map_mode & 0x01 != 0 {
        return None;
    }
    let mut title = [0u8; 21];
    title.copy_from_slice(&block[0x00..0x15]);
    Some(CartHeader {
        title,
        map_mode,
        chipset: block[0x16],
        rom_size_bytes: rom_size_from_code(block[0x17]),
        sram_size_bytes: sram_size_from_code(block[0x18]),
        fast_rom: map_mode & 0x10 != 0,
        reset_vector: u16::from_le_bytes([block[0x3C], block[0x3D]]),
    })
}

/// Parses the LoROM header from a whole (copier-stripped) ROM image.
pub fn parse_lorom(rom: &[u8]) -> Option<CartHeader> {
    let end = LOROM_HEADER_OFFSET + HEADER_LEN;
    parse_block(rom.get(LOROM_HEADER_OFFSET..end)?)
}

fn rom_size_from_code(code: u8) -> u32 {
    if code > 15 {
        0
    } else {
        1024u32 << code
    }
}

fn sram_size_from_code(code: u8) -> usize {
    if code == 0 || code > MAX_SRAM_CODE {
        0
    } else {
        1024usize << code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(map_mode: u8, sram_code: u8) -> Vec<u8> {
        let mut b = vec![0u8; HEADER_LEN];
        b[..21].copy_from_slice(&[b'A'; 21]);
        b[0x15] = map_mode;
        b[0x16] = 0x02;
        b[0x17] = 0x05; // 32 KB
        b[0x18] = sram_code;
        let checksum: u16 = 0x1234;
        let complement = checksum ^ 0xFFFF;
        b[0x1C..0x1E].copy_from_slice(&complement.to_le_bytes());
        b[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        b[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        b
    }

    #[test]
    fn parses_a_valid_lorom_header() {
        let h = parse_block(&block(0x20, 0x03)).expect("valid header");
        assert_eq!(h.title, [b'A'; 21]);
        assert_eq!(h.map_mode, 0x20);
        assert_eq!(h.chipset, 0x02);
        assert_eq!(h.rom_size_bytes, 32 * 1024);
        assert_eq!(h.sram_size_bytes, 8 * 1024);
        assert!(!h.fast_rom);
        assert_eq!(h.reset_vector, 0x8000);
    }

    #[test]
    fn rejects_a_bad_checksum_pair() {
        let mut b = block(0x20, 0x03);
        b[0x1C] ^= 0x01;
        assert!(parse_block(&b).is_none());
    }

    #[test]
    fn rejects_a_short_block() {
        assert!(parse_block(&[0u8; HEADER_LEN - 1]).is_none());
    }

    #[test]
    fn rejects_hirom_style_map_mode() {
        assert!(parse_block(&block(0x21, 0x03)).is_none());
    }

    #[test]
    fn fast_rom_follows_map_mode_bit_4() {
        assert!(parse_block(&block(0x30, 0x00)).unwrap().fast_rom);
    }

    #[test]
    fn sram_code_zero_means_no_sram() {
        assert_eq!(parse_block(&block(0x20, 0x00)).unwrap().sram_size_bytes, 0);
    }

    #[test]
    fn sram_code_above_cap_means_no_sram() {
        assert_eq!(parse_block(&block(0x20, 0x08)).unwrap().sram_size_bytes, 0);
    }

    #[test]
    fn parse_lorom_reads_the_block_at_7fc0() {
        let mut rom = vec![0u8; 0x8000];
        rom[LOROM_HEADER_OFFSET..LOROM_HEADER_OFFSET + HEADER_LEN]
            .copy_from_slice(&block(0x20, 0x03));
        assert_eq!(parse_lorom(&rom).unwrap().sram_size_bytes, 8 * 1024);
        assert!(parse_lorom(&rom[..LOROM_HEADER_OFFSET]).is_none());
    }
}
