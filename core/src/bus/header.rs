//! Cartridge header parsing for LoROM and HiROM boards.
//!
//! A header is 64 bytes. It sits at ROM offset $7FC0 on a LoROM board and at
//! $FFC0 on a HiROM board. Bus::load_rom strips any copier header first, so the
//! slice given to these functions starts at the first byte of the stripped ROM.
//!
//! Layout, relative to the header start (ASSUMPTION: from the usual cartridge
//! header convention, not yet checked against a reference):
//!   $00-$14  title (21 bytes)
//!   $15      map mode (bit 0 set = HiROM board, bit 4 = FastROM)
//!   $16      chipset
//!   $17      ROM size, log2 of KB
//!   $18      SRAM size, log2 of KB (0 = none)
//!   $1C-$1D  checksum complement (little-endian)
//!   $1E-$1F  checksum (little-endian)
//!   $3C-$3D  reset vector (CPU address $00:FFFC)
//!
//! Selection (ASSUMPTION: our own rule, informed by snes9x's header scoring,
//! used as a reference only). Both positions are scored. The higher score wins,
//! and a tie goes to LoROM. A score below MIN_SCORE means no header. The full
//! ROM checksum is not computed, so a checksum mismatch lowers the score
//! instead of rejecting the header.

use super::map::MapKind;

pub const LOROM_HEADER_OFFSET: usize = 0x7FC0;
pub const HIROM_HEADER_OFFSET: usize = 0xFFC0;
pub const HEADER_LEN: usize = 0x40;

/// Largest SRAM size code accepted: 2^7 KB = 128 KB.
/// ASSUMPTION: larger codes are treated as "no SRAM" rather than trusted.
const MAX_SRAM_CODE: u8 = 7;

/// Lowest score that counts as a header. ASSUMPTION. A valid header from the
/// header's own map scores 5, so this only rejects images with no real header.
pub const MIN_SCORE: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartHeader {
    pub title: [u8; 21],
    pub map_mode: u8,
    pub map_kind: MapKind,
    pub chipset: u8,
    pub rom_size_bytes: u32,
    pub sram_size_bytes: usize,
    pub fast_rom: bool,
    pub reset_vector: u16,
    pub checksum_ok: bool,
}

/// Parses one 64-byte header block taken from `kind`'s candidate position.
/// Returns None only when the block is too short. The checksum and map checks
/// do not reject here; `score` and `select` decide.
pub fn parse_block(block: &[u8], kind: MapKind) -> Option<CartHeader> {
    if block.len() < HEADER_LEN {
        return None;
    }
    let complement = u16::from_le_bytes([block[0x1C], block[0x1D]]);
    let checksum = u16::from_le_bytes([block[0x1E], block[0x1F]]);
    let map_mode = block[0x15];
    let mut title = [0u8; 21];
    title.copy_from_slice(&block[0x00..0x15]);
    Some(CartHeader {
        title,
        map_mode,
        map_kind: kind,
        chipset: block[0x16],
        rom_size_bytes: rom_size_from_code(block[0x17]),
        sram_size_bytes: sram_size_from_code(block[0x18]),
        fast_rom: map_mode & 0x10 != 0,
        reset_vector: u16::from_le_bytes([block[0x3C], block[0x3D]]),
        checksum_ok: complement ^ checksum == 0xFFFF,
    })
}

/// Scores a parsed header with the checks we can make without the full ROM.
/// The checksum is worth 2. Each other check is worth 1.
/// ASSUMPTION: these weights are ours. snes9x uses a similar scheme (reference only).
pub fn score(h: &CartHeader) -> u8 {
    let mut s = 0;
    if h.checksum_ok {
        s += 2;
    }
    let board_is_hirom = h.map_mode & 0x01 != 0;
    if board_is_hirom == (h.map_kind == MapKind::HiRom) {
        s += 1;
    }
    if h.reset_vector >= 0x8000 {
        s += 1;
    }
    if h.title.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
        s += 1;
    }
    s
}

/// Chooses the header for a whole (copier-stripped) ROM image.
/// Returns None when no candidate reaches MIN_SCORE.
pub fn select(rom: &[u8]) -> Option<CartHeader> {
    let mut best: Option<(u8, CartHeader)> = None;
    // LoROM is tried first. The strict `>` below keeps LoROM on a tie.
    for kind in [MapKind::LoRom, MapKind::HiRom] {
        let Some(h) = candidate(rom, kind) else {
            continue;
        };
        let s = score(&h);
        let better = match best {
            None => true,
            Some((best_score, _)) => s > best_score,
        };
        if s >= MIN_SCORE && better {
            best = Some((s, h));
        }
    }
    best.map(|(_, h)| h)
}

/// Parses the header block at `kind`'s position in the image, if the image is long enough.
fn candidate(rom: &[u8], kind: MapKind) -> Option<CartHeader> {
    let at = match kind {
        MapKind::LoRom => LOROM_HEADER_OFFSET,
        MapKind::HiRom => HIROM_HEADER_OFFSET,
    };
    parse_block(rom.get(at..at + HEADER_LEN)?, kind)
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
        let h = parse_block(&block(0x20, 0x03), MapKind::LoRom).expect("valid header");
        assert_eq!(h.title, [b'A'; 21]);
        assert_eq!(h.map_mode, 0x20);
        assert_eq!(h.map_kind, MapKind::LoRom);
        assert_eq!(h.chipset, 0x02);
        assert_eq!(h.rom_size_bytes, 32 * 1024);
        assert_eq!(h.sram_size_bytes, 8 * 1024);
        assert!(!h.fast_rom);
        assert!(h.checksum_ok);
        assert_eq!(h.reset_vector, 0x8000);
    }

    #[test]
    fn bad_checksum_is_flagged_not_rejected() {
        let mut b = block(0x20, 0x03);
        b[0x1C] ^= 0x01;
        let h = parse_block(&b, MapKind::LoRom).expect("still parses");
        assert!(!h.checksum_ok);
    }

    #[test]
    fn rejects_a_short_block() {
        assert!(parse_block(&[0u8; HEADER_LEN - 1], MapKind::LoRom).is_none());
    }

    #[test]
    fn hirom_style_map_mode_parses_as_hirom() {
        let h = parse_block(&block(0x21, 0x03), MapKind::HiRom).expect("header");
        assert_eq!(h.map_kind, MapKind::HiRom);
        assert_eq!(score(&h), 5);
    }

    #[test]
    fn fast_rom_follows_map_mode_bit_4() {
        assert!(
            parse_block(&block(0x30, 0x00), MapKind::LoRom)
                .unwrap()
                .fast_rom
        );
    }

    #[test]
    fn sram_code_zero_means_no_sram() {
        let h = parse_block(&block(0x20, 0x00), MapKind::LoRom).unwrap();
        assert_eq!(h.sram_size_bytes, 0);
    }

    #[test]
    fn sram_code_above_cap_means_no_sram() {
        let h = parse_block(&block(0x20, 0x08), MapKind::LoRom).unwrap();
        assert_eq!(h.sram_size_bytes, 0);
    }

    #[test]
    fn score_weights_each_check() {
        let good = parse_block(&block(0x20, 0x03), MapKind::LoRom).unwrap();
        assert_eq!(score(&good), 5);
        let wrong_kind = parse_block(&block(0x20, 0x03), MapKind::HiRom).unwrap();
        assert_eq!(score(&wrong_kind), 4);
        let mut bad = block(0x20, 0x03);
        bad[0x1C] ^= 0x01;
        let bad_checksum = parse_block(&bad, MapKind::LoRom).unwrap();
        assert_eq!(score(&bad_checksum), 3);
    }

    #[test]
    fn select_finds_a_lorom_header_at_7fc0() {
        let mut rom = vec![0u8; 0x8000];
        rom[LOROM_HEADER_OFFSET..LOROM_HEADER_OFFSET + HEADER_LEN]
            .copy_from_slice(&block(0x20, 0x03));
        let h = select(&rom).expect("LoROM header");
        assert_eq!(h.map_kind, MapKind::LoRom);
        assert_eq!(h.sram_size_bytes, 8 * 1024);
        assert!(select(&rom[..LOROM_HEADER_OFFSET]).is_none());
    }

    #[test]
    fn select_prefers_hirom_for_a_valid_hirom_header() {
        let mut rom = vec![0u8; 0x10000];
        rom[HIROM_HEADER_OFFSET..HIROM_HEADER_OFFSET + HEADER_LEN]
            .copy_from_slice(&block(0x31, 0x00));
        let h = select(&rom).expect("HiROM header");
        assert_eq!(h.map_kind, MapKind::HiRom);
        assert!(h.fast_rom);
    }

    #[test]
    fn ties_go_to_lorom() {
        let mut rom = vec![0u8; 0x10000];
        rom[LOROM_HEADER_OFFSET..LOROM_HEADER_OFFSET + HEADER_LEN]
            .copy_from_slice(&block(0x20, 0x00));
        rom[HIROM_HEADER_OFFSET..HIROM_HEADER_OFFSET + HEADER_LEN]
            .copy_from_slice(&block(0x21, 0x00));
        assert_eq!(select(&rom).map(|h| h.map_kind), Some(MapKind::LoRom));
    }

    #[test]
    fn select_rejects_images_without_a_plausible_header() {
        assert!(select(&vec![0u8; 0x10000]).is_none());
    }
}
