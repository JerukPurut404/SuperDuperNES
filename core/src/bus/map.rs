//! Cartridge memory maps. A map kind decides how a bank and offset land on
//! ROM, SRAM, WRAM or I/O. LoROM and HiROM are the two layouts we support.
//!
//! The kind comes from the header chosen at load time. It is not stored in
//! save states: the ROM CRC already pins the header bytes.

use super::hirom;
use super::lorom::{self, Region};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    LoRom,
    HiRom,
}

pub fn decode(kind: MapKind, bank: u8, offset: u16) -> Region {
    match kind {
        MapKind::LoRom => lorom::decode(bank, offset),
        MapKind::HiRom => hirom::decode(bank, offset),
    }
}

pub fn access_cycles(kind: MapKind, bank: u8, offset: u16, fast_rom: bool) -> u64 {
    match kind {
        MapKind::LoRom => lorom::access_cycles(bank, offset, fast_rom),
        MapKind::HiRom => hirom::access_cycles(bank, offset, fast_rom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_kind_selects_the_decoder() {
        assert_eq!(decode(MapKind::LoRom, 0x40, 0x8000), Region::Rom(0x20_0000));
        assert_eq!(decode(MapKind::HiRom, 0x40, 0x8000), Region::Rom(0x8000));
    }
}
