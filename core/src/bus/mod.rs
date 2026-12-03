//! The SNES system bus: 24-bit address space, work RAM, cartridge ROM,
//! open-bus behavior, and the master-clock cost of every CPU access.
//!
//! Timing model for now: `read` and `write` add their cost to `clock`.
//! `peek` and `peek_u16` are debugger-style reads that cost nothing.

pub mod lorom;

use crate::state::{StateError, StateReader, StateWriter};
use lorom::{access_cycles, decode, Region};

pub const WRAM_SIZE: usize = 128 * 1024;
const ADDRESS_MASK: u32 = 0x00FF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenBusMode {
    /// Unmapped reads return the last byte that crossed the data bus (hardware-like).
    LastValue,
    /// Unmapped reads return 0. Handy for tests. Not hardware behavior.
    Zero,
}

impl OpenBusMode {
    fn to_u8(self) -> u8 {
        match self {
            Self::LastValue => 0,
            Self::Zero => 1,
        }
    }

    fn from_u8(value: u8) -> Result<Self, StateError> {
        match value {
            0 => Ok(Self::LastValue),
            1 => Ok(Self::Zero),
            _ => Err(StateError::BadValue),
        }
    }
}

pub struct Bus {
    /// Master-clock ticks spent on CPU bus accesses so far.
    pub clock: u64,
    /// When true, banks $80-$FF use 6-cycle ROM timing (MEMSEL, $420D later).
    pub fast_rom: bool,
    pub open_bus_mode: OpenBusMode,
    wram: Vec<u8>,
    rom: Vec<u8>,
    open_bus: u8,
}

impl Bus {
    pub fn new() -> Self {
        Self {
            clock: 0,
            fast_rom: false,
            open_bus_mode: OpenBusMode::LastValue,
            // Allocated once here. Hot-path code never allocates.
            wram: vec![0; WRAM_SIZE],
            rom: Vec::new(),
            open_bus: 0,
        }
    }

    /// Stores a ROM image. A 512-byte copier header is removed when present.
    pub fn load_rom(&mut self, image: &[u8]) {
        self.rom = if image.len() % 1024 == 512 {
            image[512..].to_vec()
        } else {
            image.to_vec()
        };
    }

    pub fn rom_len(&self) -> usize {
        self.rom.len()
    }

    /// A CPU read: charges the access cost and updates the open-bus latch.
    pub fn read(&mut self, addr: u32) -> u8 {
        let addr = addr & ADDRESS_MASK;
        let (bank, offset) = split(addr);
        self.clock += access_cycles(bank, offset, self.fast_rom);
        let value = self
            .lookup(bank, offset)
            .unwrap_or_else(|| self.unmapped_value());
        self.open_bus = value;
        value
    }

    /// A CPU write: charges the access cost. Writes to ROM and unmapped space are dropped.
    pub fn write(&mut self, addr: u32, value: u8) {
        let addr = addr & ADDRESS_MASK;
        let (bank, offset) = split(addr);
        self.clock += access_cycles(bank, offset, self.fast_rom);
        self.open_bus = value;
        if let Region::Wram(index) = decode(bank, offset) {
            self.wram[index as usize] = value;
        }
    }

    /// Side-effect-free read for debuggers and reset vectors.
    pub fn peek(&self, addr: u32) -> u8 {
        let addr = addr & ADDRESS_MASK;
        let (bank, offset) = split(addr);
        self.lookup(bank, offset)
            .unwrap_or_else(|| self.unmapped_value())
    }

    pub fn peek_u16(&self, addr: u32) -> u16 {
        let lo = self.peek(addr);
        let hi = self.peek(addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    /// Returns the byte stored at this bank and offset, or None if nothing answers.
    fn lookup(&self, bank: u8, offset: u16) -> Option<u8> {
        match decode(bank, offset) {
            Region::Wram(index) => Some(self.wram[index as usize]),
            Region::Rom(index) => {
                if self.rom.is_empty() {
                    None
                } else {
                    Some(self.rom[(index as usize) % self.rom.len()])
                }
            }
            Region::Io | Region::OpenBus => None,
        }
    }

    fn unmapped_value(&self) -> u8 {
        match self.open_bus_mode {
            OpenBusMode::LastValue => self.open_bus,
            OpenBusMode::Zero => 0,
        }
    }

    pub fn save(&self, out: &mut StateWriter) {
        out.put_u64(self.clock);
        out.put_bool(self.fast_rom);
        out.put_u8(self.open_bus_mode.to_u8());
        out.put_u8(self.open_bus);
        out.put_u32(self.rom.len() as u32);
        out.put_bytes(&self.wram);
    }

    pub fn load(&mut self, input: &mut StateReader) -> Result<(), StateError> {
        self.clock = input.get_u64()?;
        self.fast_rom = input.get_bool()?;
        self.open_bus_mode = OpenBusMode::from_u8(input.get_u8()?)?;
        self.open_bus = input.get_u8()?;
        // Save states do not contain the ROM, so the loaded ROM must be the same size.
        let rom_len = input.get_u32()? as usize;
        if rom_len != self.rom.len() {
            return Err(StateError::RomMismatch);
        }
        let wram = input.get_bytes(WRAM_SIZE)?;
        self.wram.copy_from_slice(&wram);
        Ok(())
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

fn split(addr: u32) -> (u8, u16) {
    ((addr >> 16) as u8, addr as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB ROM whose byte at index i is (i >> 8), so each 256-byte page is recognizable.
    fn sample_rom() -> Vec<u8> {
        (0..0x10000u32).map(|i| (i >> 8) as u8).collect()
    }

    #[test]
    fn wram_mirrors_in_banks_00_and_80() {
        let mut bus = Bus::new();
        bus.write(0x00_0123, 0x5A);
        assert_eq!(bus.peek(0x80_0123), 0x5A);
        assert_eq!(bus.peek(0x7E_0123), 0x5A);
    }

    #[test]
    fn full_wram_reaches_last_byte() {
        let mut bus = Bus::new();
        bus.write(0x7F_FFFF, 0xC3);
        assert_eq!(bus.peek(0x7F_FFFF), 0xC3);
        assert_eq!(bus.peek(0x7E_0000), 0);
    }

    #[test]
    fn io_range_is_not_wram() {
        let mut bus = Bus::new();
        bus.write(0x00_2000, 0x77);
        assert_eq!(bus.peek(0x7E_2000), 0);
    }

    #[test]
    fn lorom_banks_select_32k_pages() {
        let mut bus = Bus::new();
        bus.load_rom(&sample_rom());
        assert_eq!(bus.peek(0x00_8000), 0x00);
        assert_eq!(bus.peek(0x01_8000), 0x80);
        assert_eq!(bus.peek(0x81_8000), 0x80); // $81 mirrors $01
    }

    #[test]
    fn small_rom_mirrors_past_its_end() {
        let mut bus = Bus::new();
        bus.load_rom(&sample_rom());
        // Bank $02 would point past the 64 KB image, so it wraps to the start.
        assert_eq!(bus.peek(0x02_8000), bus.peek(0x00_8000));
    }

    #[test]
    fn copier_header_is_stripped() {
        let mut image = vec![0xEEu8; 512];
        image.extend(sample_rom());
        let mut bus = Bus::new();
        bus.load_rom(&image);
        assert_eq!(bus.rom_len(), 0x10000);
        assert_eq!(bus.peek(0x00_8100), 0x01);
    }

    #[test]
    fn rom_writes_are_ignored() {
        let mut bus = Bus::new();
        bus.load_rom(&sample_rom());
        bus.write(0x00_8100, 0xFF);
        assert_eq!(bus.peek(0x00_8100), 0x01);
    }

    #[test]
    fn unmapped_reads_return_last_bus_value() {
        let mut bus = Bus::new();
        bus.load_rom(&sample_rom());
        let last = bus.read(0x00_8100);
        assert_eq!(bus.read(0x00_2100), last);
    }

    #[test]
    fn zero_open_bus_mode_reads_zero() {
        let mut bus = Bus::new();
        bus.load_rom(&sample_rom());
        bus.open_bus_mode = OpenBusMode::Zero;
        bus.read(0x00_8100);
        assert_eq!(bus.read(0x00_2100), 0);
    }

    #[test]
    fn every_cpu_access_advances_the_clock() {
        let mut bus = Bus::new();
        bus.read(0x00_0000); // 8 cycles
        bus.write(0x00_2100, 0); // 6 cycles
        assert_eq!(bus.clock, 14);
    }

    #[test]
    fn peek_does_not_touch_the_clock() {
        let bus = Bus::new();
        let _ = bus.peek(0x00_0000);
        assert_eq!(bus.clock, 0);
    }
}
