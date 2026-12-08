//! The SNES system bus: 24-bit address space, work RAM, the WRAM data port
//! at $2180-$2183, cartridge ROM, cartridge SRAM, system registers at
//! $4200-$421F, DMA registers at $4300-$437F, open-bus behavior, and the
//! master-clock cost of every CPU access.
//!
//! Timing model: `read` and `write` add their cost to `clock`. `peek` and
//! `peek_u16` are debugger-style reads that cost nothing. DMA byte moves use
//! `dma_a_read`, `dma_a_write`, `dma_b_read`, and `dma_b_write`. They have the
//! same register effects as CPU accesses, but the caller charges the clock.

pub mod crc;
pub mod header;
pub mod hirom;
pub mod lorom;
pub mod map;
pub mod sram;

use crate::apu::{Apu, APU_FIRST, APU_LAST};
use crate::dma::{Dma, DMA_FIRST, DMA_LAST, HDMAEN, MDMAEN};
use crate::joypad::{JOYSER0, JOYSER1};
use crate::ppu::Ppu;
use crate::state::{StateError, StateReader, StateWriter};
use crate::sysregs::{Requests, SysRegs};
use crc::crc32;
use lorom::Region;
use map::MapKind;

pub const WRAM_SIZE: usize = 128 * 1024;
const ADDRESS_MASK: u32 = 0x00FF_FFFF;

/// WRAM data port: $2180 reads and writes WRAM; $2181-$2183 set a 17-bit address.
const WMDATA: u16 = 0x2180;
const WMADDL: u16 = 0x2181;
const WMADDM: u16 = 0x2182;
const WMADDH: u16 = 0x2183;
/// Largest WRAM port address (17 bits).
const WRAM_ADDR_MASK: u32 = 0x1_FFFF;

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

/// Bus state decoded from a save state but not yet applied. Holding it as a
/// separate value lets `Machine::load_state` check everything before changing anything.
#[derive(Debug)]
pub struct BusState {
    clock: u64,
    fast_rom: bool,
    open_bus_mode: OpenBusMode,
    open_bus: u8,
    wram_addr: u32,
    wram: Vec<u8>,
    sram: Vec<u8>,
}

pub struct Bus {
    /// Master-clock ticks spent on CPU bus accesses so far.
    pub clock: u64,
    /// When true, banks $80-$FF use 6-cycle ROM timing (combined with MEMSEL).
    pub fast_rom: bool,
    pub open_bus_mode: OpenBusMode,
    /// Memory map of the loaded cartridge, set by `load_rom` from the header.
    map: MapKind,
    /// Header chosen by `load_rom`. None when no plausible header was found.
    header: Option<header::CartHeader>,
    /// System registers at $4200-$421F. Public so the frame code can drive them.
    pub sysregs: SysRegs,
    /// DMA channel registers and $420C. Public so the machine can run transfers.
    pub dma: Dma,
    // PPU registers and video memory. Public for the frame code and tests.
    pub ppu: Ppu,
    /// SPC700 side of the CPU ports, audio RAM, and the DSP register file.
    pub apu: Apu,
    /// Channels selected by $420B writes that have not started yet.
    /// The machine takes this after each write.
    dma_request: u8,
    /// Interrupt requests from register writes. `Machine` takes them after each access.
    pending: Requests,
    wram: Vec<u8>,
    /// WRAM data port address (17 bits).
    wram_addr: u32,
    /// Cartridge SRAM. Sized from the header by `load_rom`. Empty when the cartridge has none.
    sram: Vec<u8>,
    rom: Vec<u8>,
    /// CRC-32 of `rom` after the copier header is removed. Saved in states to
    /// confirm the same ROM is loaded.
    rom_crc: u32,
    open_bus: u8,
}

impl Bus {
    pub fn new() -> Self {
        Self {
            clock: 0,
            fast_rom: false,
            open_bus_mode: OpenBusMode::LastValue,
            map: MapKind::LoRom,
            header: None,
            sysregs: SysRegs::default(),
            dma: Dma::default(),
            ppu: Ppu::default(),
            apu: Apu::new(),
            dma_request: 0,
            pending: Requests::default(),
            // Allocated once here. Hot-path code never allocates.
            wram: vec![0; WRAM_SIZE],
            wram_addr: 0,
            sram: Vec::new(),
            rom: Vec::new(),
            rom_crc: 0, // CRC-32 of an empty image
            open_bus: 0,
        }
    }

    /// Stores a ROM image. A 512-byte copier header is removed when present.
    /// Clears WRAM, system registers, DMA registers, the WRAM port address,
    /// pending interrupt requests, and the PPU and APU.
    /// Cartridge SRAM is zeroed and resized from the header. The frontend must
    /// call `load_sram` after this to restore a saved `.srm` file.
    pub fn load_rom(&mut self, image: &[u8]) {
        self.sysregs = SysRegs::default();
        self.dma = Dma::default();
        self.ppu = Ppu::default();
        self.apu = Apu::starting_at(self.clock);
        self.dma_request = 0;
        self.wram_addr = 0;
        // A reload starts from the same state as a fresh power-on.
        self.wram.fill(0);
        self.pending = Requests::default();
        self.open_bus = 0;
        self.rom = if image.len() % 1024 == 512 {
            image[512..].to_vec()
        } else {
            image.to_vec()
        };
        self.rom_crc = crc32(&self.rom);
        // ASSUMPTION: a ROM with no plausible header runs as LoROM, SlowROM, with no SRAM.
        self.header = header::select(&self.rom);
        self.map = self.header.map_or(MapKind::LoRom, |h| h.map_kind);
        self.fast_rom = self.header.is_some_and(|h| h.fast_rom);
        self.sram = vec![0; self.header.map_or(0, |h| h.sram_size_bytes)];
    }

    pub fn rom_len(&self) -> usize {
        self.rom.len()
    }

    /// CRC-32 of the ROM data, with any copier header removed.
    pub fn rom_crc(&self) -> u32 {
        self.rom_crc
    }
    /// Header chosen at load time, or None when no plausible header was found.
    pub fn cart_header(&self) -> Option<header::CartHeader> {
        self.header
    }
    /// Memory map of the loaded cartridge.
    pub fn map_kind(&self) -> MapKind {
        self.map
    }

    /// Current cartridge SRAM contents. Empty when the cartridge has no SRAM.
    pub fn sram(&self) -> &[u8] {
        &self.sram
    }

    /// Replaces SRAM contents. Returns false and changes nothing when the length
    /// does not match the header's SRAM size.
    pub fn load_sram(&mut self, data: &[u8]) -> bool {
        if data.len() != self.sram.len() {
            return false;
        }
        self.sram.copy_from_slice(data);
        true
    }

    /// A CPU read: charges the access cost and updates the open-bus latch.
    pub fn read(&mut self, addr: u32) -> u8 {
        let addr = addr & ADDRESS_MASK;
        let (bank, offset) = split(addr);
        self.clock += map::access_cycles(
            self.map,
            bank,
            offset,
            self.fast_rom && self.sysregs.memsel(),
        );
        self.read_effect(bank, offset)
    }

    /// A CPU write: charges the access cost. Writes to ROM and unmapped space are dropped.
    pub fn write(&mut self, addr: u32, value: u8) {
        let addr = addr & ADDRESS_MASK;
        let (bank, offset) = split(addr);
        self.clock += map::access_cycles(
            self.map,
            bank,
            offset,
            self.fast_rom && self.sysregs.memsel(),
        );
        self.write_effect(bank, offset, value);
    }

    /// DMA read on the A-bus side. Same effects as a CPU read; no clock charge.
    pub fn dma_a_read(&mut self, addr: u32) -> u8 {
        let (bank, offset) = split(addr & ADDRESS_MASK);
        self.read_effect(bank, offset)
    }

    /// DMA write on the A-bus side. Same effects as a CPU write; no clock charge.
    pub fn dma_a_write(&mut self, addr: u32, value: u8) {
        let (bank, offset) = split(addr & ADDRESS_MASK);
        self.write_effect(bank, offset, value);
    }

    /// DMA read from the B-bus ($2100-$21FF). No clock charge.
    /// B-bus registers that no device answers return open bus.
    pub fn dma_b_read(&mut self, reg: u16) -> u8 {
        let found = self.io_read(reg);
        let value = found.unwrap_or_else(|| self.unmapped_value());
        self.open_bus = value;
        value
    }

    /// DMA write to the B-bus ($2100-$21FF). No clock charge.
    pub fn dma_b_write(&mut self, reg: u16, value: u8) {
        self.open_bus = value;
        self.io_write(reg, value);
    }

    /// Returns the channels selected by $420B writes since the last call, and clears them.
    pub fn take_dma_request(&mut self) -> u8 {
        std::mem::take(&mut self.dma_request)
    }

    /// Returns the interrupt requests raised since the last call, and clears them.
    pub fn take_requests(&mut self) -> Requests {
        std::mem::take(&mut self.pending)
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

    /// Runs the effects of a read (side effects included) and updates the open-bus latch.
    fn read_effect(&mut self, bank: u8, offset: u16) -> u8 {
        let found = match map::decode(self.map, bank, offset) {
            // Some registers clear a flag when read, so this path needs &mut self.
            Region::Io => self.io_read(offset),
            Region::Wram(_) | Region::Rom(_) | Region::Sram(_) | Region::OpenBus => {
                self.lookup(bank, offset)
            }
        };
        let value = found.unwrap_or_else(|| self.unmapped_value());
        self.open_bus = value;
        value
    }

    /// Runs the effects of a write and updates the open-bus latch.
    fn write_effect(&mut self, bank: u8, offset: u16, value: u8) {
        self.open_bus = value;
        match map::decode(self.map, bank, offset) {
            Region::Wram(index) => self.wram[index as usize] = value,
            Region::Sram(linear) => {
                if let Some(slot) = self.sram_slot(linear) {
                    self.sram[slot] = value;
                }
            }
            Region::Io => self.io_write(offset, value),
            Region::Rom(_) | Region::OpenBus => {}
        }
    }

    /// Register reads in $2000-$5FFF. None means open bus.
    fn io_read(&mut self, offset: u16) -> Option<u8> {
        match offset {
            WMDATA => Some(self.wram_port_read()),
            DMA_FIRST..=DMA_LAST => self.dma.read(offset),
            APU_FIRST..=APU_LAST => Some(
                self.apu
                    .cpu_read(usize::from(offset - APU_FIRST), self.clock),
            ),
            _ if Ppu::owns(offset) => self.ppu.read(offset),
            JOYSER0 | JOYSER1 => Some(self.sysregs.serial_read(offset, self.open_bus)),
            _ => self.sysregs.read(offset),
        }
    }

    /// Register writes in $2000-$5FFF.
    fn io_write(&mut self, offset: u16, value: u8) {
        match offset {
            WMDATA => self.wram_port_write(value),
            WMADDL => self.wram_addr = (self.wram_addr & 0x1_FF00) | u32::from(value),
            WMADDM => self.wram_addr = (self.wram_addr & 0x1_00FF) | (u32::from(value) << 8),
            WMADDH => self.wram_addr = (self.wram_addr & 0x0_FFFF) | (u32::from(value & 1) << 16),
            MDMAEN => self.dma_request |= value,
            HDMAEN => self.dma.hdmaen = value,
            DMA_FIRST..=DMA_LAST => self.dma.write(offset, value),
            APU_FIRST..=APU_LAST => {
                self.apu
                    .cpu_write(usize::from(offset - APU_FIRST), value, self.clock);
            }
            _ if Ppu::owns(offset) => self.ppu.write(offset, value),
            JOYSER0 => self.sysregs.serial_strobe(value),
            JOYSER1 => {}
            _ => {
                let requests = self.sysregs.write(offset, value);
                self.pending = self.pending.merge(requests);
            }
        }
    }

    /// Register values in $2000-$5FFF without side effects.
    fn io_peek(&self, offset: u16) -> Option<u8> {
        match offset {
            WMDATA => Some(self.wram[self.wram_addr as usize]),
            DMA_FIRST..=DMA_LAST => self.dma.read(offset),
            APU_FIRST..=APU_LAST => Some(self.apu.peek_cpu(usize::from(offset - APU_FIRST))),
            _ if Ppu::owns(offset) => self.ppu.peek(offset),
            JOYSER0 | JOYSER1 => Some(self.sysregs.serial_peek(offset, self.open_bus)),
            _ => self.sysregs.peek(offset),
        }
    }

    /// $2180 read: returns the byte at the port address, then advances it.
    fn wram_port_read(&mut self) -> u8 {
        let value = self.wram[self.wram_addr as usize];
        self.wram_addr = (self.wram_addr + 1) & WRAM_ADDR_MASK;
        value
    }

    /// $2180 write: stores the byte at the port address, then advances it.
    fn wram_port_write(&mut self, value: u8) {
        self.wram[self.wram_addr as usize] = value;
        self.wram_addr = (self.wram_addr + 1) & WRAM_ADDR_MASK;
    }

    /// Returns the byte stored at this bank and offset, or None if nothing answers.
    fn lookup(&self, bank: u8, offset: u16) -> Option<u8> {
        match map::decode(self.map, bank, offset) {
            Region::Wram(index) => Some(self.wram[index as usize]),
            Region::Rom(index) => {
                if self.rom.is_empty() {
                    None
                } else {
                    Some(self.rom[(index as usize) % self.rom.len()])
                }
            }
            Region::Sram(linear) => self.sram_slot(linear).map(|slot| self.sram[slot]),
            Region::Io => self.io_peek(offset),
            Region::OpenBus => None,
        }
    }

    /// Index into the SRAM buffer for an unbounded SRAM offset.
    /// None when the cartridge has no SRAM.
    fn sram_slot(&self, linear: u32) -> Option<usize> {
        if self.sram.is_empty() {
            None
        } else {
            Some((linear as usize) % self.sram.len())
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
        out.put_u32(self.wram_addr);
        out.put_u32(self.rom.len() as u32);
        out.put_u32(self.rom_crc);
        out.put_bytes(&self.wram);
        out.put_u32(self.sram.len() as u32);
        out.put_bytes(&self.sram);
    }

    /// Phase 1 of loading: decodes and checks the bus chunk. Changes nothing.
    pub fn parse_state(&self, input: &mut StateReader) -> Result<BusState, StateError> {
        let clock = input.get_u64()?;
        let fast_rom = input.get_bool()?;
        let open_bus_mode = OpenBusMode::from_u8(input.get_u8()?)?;
        let open_bus = input.get_u8()?;
        let wram_addr = input.get_u32()?;
        if wram_addr > WRAM_ADDR_MASK {
            return Err(StateError::BadValue);
        }

        // Save states do not contain the ROM. The loaded ROM must have the same
        // length and the same CRC-32 as the one that was saved.
        let rom_len = input.get_u32()? as usize;
        let rom_crc = input.get_u32()?;
        if rom_len != self.rom.len() || rom_crc != self.rom_crc {
            return Err(StateError::RomMismatch);
        }

        let wram = input.get_bytes(WRAM_SIZE)?;

        // The ROM CRC already matched, so the header gives the same SRAM size.
        // A different length here means the data is corrupt.
        let sram_len = input.get_u32()? as usize;
        if sram_len != self.sram.len() {
            return Err(StateError::BadValue);
        }
        let sram = input.get_bytes(sram_len)?;

        Ok(BusState {
            clock,
            fast_rom,
            open_bus_mode,
            open_bus,
            wram_addr,
            wram,
            sram,
        })
    }

    /// Phase 2 of loading: copies a parsed state in. Cannot fail.
    pub fn commit_state(&mut self, state: BusState) {
        self.clock = state.clock;
        self.fast_rom = state.fast_rom;
        self.open_bus_mode = state.open_bus_mode;
        self.open_bus = state.open_bus;
        self.wram_addr = state.wram_addr;
        // copy_from_slice reuses the existing buffers instead of allocating.
        // parse_state guarantees both lengths match.
        self.wram.copy_from_slice(&state.wram);
        self.sram.copy_from_slice(&state.sram);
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
    use crate::state::{StateReader, StateWriter};

    /// 64 KB ROM whose byte at index i is (i >> 8), so each 256-byte page is recognizable.
    fn sample_rom() -> Vec<u8> {
        (0..0x10000u32).map(|i| (i >> 8) as u8).collect()
    }

    /// 32 KB LoROM image with a valid header whose SRAM size code is `sram_code`.
    fn rom_with_sram(sram_code: u8) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        let h = 0x7FC0;
        rom[h + 0x15] = 0x20;
        rom[h + 0x17] = 0x05;
        rom[h + 0x18] = sram_code;
        let checksum: u16 = 0x1234;
        rom[h + 0x1C..h + 0x1E].copy_from_slice(&(checksum ^ 0xFFFF).to_le_bytes());
        rom[h + 0x1E..h + 0x20].copy_from_slice(&checksum.to_le_bytes());
        rom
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
    fn wram_port_read_advances_and_peek_does_not() {
        let mut bus = Bus::new();
        bus.write(0x7E_0000, 0x11);
        bus.write(0x7E_0001, 0x22);
        assert_eq!(bus.peek(0x00_2180), 0x11);
        assert_eq!(bus.peek(0x00_2180), 0x11);
        assert_eq!(bus.read(0x00_2180), 0x11);
        assert_eq!(bus.read(0x00_2180), 0x22);
    }

    #[test]
    fn wram_port_address_is_17_bits_and_wraps() {
        let mut bus = Bus::new();
        bus.write(0x00_2181, 0xFF);
        bus.write(0x00_2182, 0xFF);
        bus.write(0x00_2183, 0x03); // only bit 0 counts
        assert_eq!(bus.wram_addr, 0x1_FFFF);
        bus.write(0x00_2180, 0xAB);
        assert_eq!(bus.peek(0x7F_FFFF), 0xAB);
        assert_eq!(bus.wram_addr, 0);
    }

    #[test]
    fn wram_port_address_survives_a_bus_state_round_trip() {
        let mut a = Bus::new();
        a.write(0x00_2181, 0x34);
        a.write(0x00_2182, 0x12);
        let mut w = StateWriter::new();
        a.save(&mut w);

        let mut b = Bus::new();
        let mut r = StateReader::new(w.into_bytes());
        let state = b.parse_state(&mut r).expect("state should parse");
        b.commit_state(state);
        assert_eq!(b.wram_addr, 0x1234);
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
    fn crc_ignores_copier_header() {
        let plain = sample_rom();
        let mut headered = vec![0xEEu8; 512];
        headered.extend(&plain);

        let mut a = Bus::new();
        a.load_rom(&plain);
        let mut b = Bus::new();
        b.load_rom(&headered);
        assert_eq!(a.rom_crc(), b.rom_crc());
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

    #[test]
    fn sram_is_sized_from_the_header() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        assert_eq!(bus.sram().len(), 8 * 1024);
        assert!(bus.sram().iter().all(|&b| b == 0));
    }

    #[test]
    fn sram_reads_and_writes_in_bank_70() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        bus.write(0x70_0010, 0xAB);
        assert_eq!(bus.read(0x70_0010), 0xAB);
        assert_eq!(bus.peek(0x70_0010), 0xAB);
    }

    #[test]
    fn sram_mirrors_through_f0_banks() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        bus.write(0x72_0005, 0x3C);
        assert_eq!(bus.peek(0xF2_0005), 0x3C);
    }

    #[test]
    fn sram_is_separate_from_wram() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        bus.write(0x70_0010, 0x11);
        assert_eq!(bus.peek(0x7E_0010), 0);
    }

    #[test]
    fn sram_is_absent_when_header_says_none() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x00));
        assert!(bus.sram().is_empty());
        assert_eq!(bus.peek(0x70_0010), 0);
    }

    #[test]
    fn sram_upper_half_is_rom_not_sram() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        let before = bus.peek(0x70_8000);
        bus.write(0x70_8000, before.wrapping_add(1));
        assert_eq!(bus.peek(0x70_8000), before); // ROM write dropped
        assert!(bus.sram().iter().all(|&b| b == 0));
    }

    #[test]
    fn sram_access_costs_eight_cycles_even_with_fastrom() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        bus.fast_rom = true;
        let _ = bus.sysregs.write(crate::sysregs::MEMSEL, 0x01);
        bus.read(0xF0_0000);
        assert_eq!(bus.clock, 8);
    }

    #[test]
    fn sram_survives_a_bus_state_round_trip() {
        let rom = rom_with_sram(0x03);
        let mut a = Bus::new();
        a.load_rom(&rom);
        a.write(0x70_0100, 0x7A);
        let mut w = StateWriter::new();
        a.save(&mut w);

        let mut b = Bus::new();
        b.load_rom(&rom);
        let mut r = StateReader::new(w.into_bytes());
        let state = b.parse_state(&mut r).expect("state should parse");
        b.commit_state(state);
        assert_eq!(b.peek(0x70_0100), 0x7A);
    }

    #[test]
    fn load_sram_rejects_wrong_length() {
        let mut bus = Bus::new();
        bus.load_rom(&rom_with_sram(0x03));
        assert!(!bus.load_sram(&[0u8; 16]));
        let data = [0x55u8; 8 * 1024];
        assert!(bus.load_sram(&data));
        assert_eq!(bus.peek(0x70_0000), 0x55);
    }

    #[test]
    fn system_registers_route_through_the_bus() {
        let mut bus = Bus::new();
        let _ = bus.sysregs.on_vblank_start();
        bus.write(0x00_4200, 0x80); // NMI enable while the vblank flag is set
        assert!(bus.take_requests().nmi);
        assert_eq!(bus.take_requests(), Requests::default());
        assert_eq!(bus.read(0x80_4210), 0x82); // bank $80 mirror, flag and CPU version
        assert_eq!(bus.read(0x00_4210), 0x02); // the first read cleared the flag
    }
}

#[cfg(test)]
mod memsel_tests {
    use super::*;

    /// A 32 KB LoROM image with a valid header at $7FC0 and the given map mode.
    /// ASSUMPTION: a complement/checksum pair of $0000/$FFFF passes the header check.
    fn memsel_test_rom(map_mode: u8) -> Vec<u8> {
        let mut rom = vec![0xEAu8; 0x8000];
        rom[0x7FD5] = map_mode;
        rom[0x7FD7] = 0x05; // ROM size: 32 KB
        rom[0x7FDC..0x7FDE].copy_from_slice(&0u16.to_le_bytes()); // complement
        rom[0x7FDE..0x7FE0].copy_from_slice(&0xFFFFu16.to_le_bytes()); // checksum
        rom[0x7FFC..0x7FFE].copy_from_slice(&0x8000u16.to_le_bytes()); // reset vector
        rom
    }

    /// Master cycles that one read of `addr` costs.
    fn read_cost(bus: &mut Bus, addr: u32) -> u64 {
        let before = bus.clock;
        let _ = bus.read(addr);
        bus.clock - before
    }

    #[test]
    fn fastrom_header_is_fast_in_bank_80_only_after_memsel() {
        let mut bus = Bus::new();
        bus.load_rom(&memsel_test_rom(0x30));
        assert_eq!(read_cost(&mut bus, 0x80_8000), 8);
        let _ = bus.sysregs.write(crate::sysregs::MEMSEL, 0x01);
        assert_eq!(read_cost(&mut bus, 0x80_8000), 6);
        // Bank $00 stays slow even with MEMSEL set.
        assert_eq!(read_cost(&mut bus, 0x00_8000), 8);
    }

    #[test]
    fn slowrom_header_ignores_memsel() {
        // The fast test above shows MEMSEL works, so this result is meaningful.
        let mut bus = Bus::new();
        bus.load_rom(&memsel_test_rom(0x20));
        let _ = bus.sysregs.write(crate::sysregs::MEMSEL, 0x01);
        assert_eq!(read_cost(&mut bus, 0x80_8000), 8);
    }
}

#[cfg(test)]
mod ppu_routing_tests {
    use super::*;

    #[test]
    fn ppu_registers_are_routed_to_the_ppu() {
        let mut bus = Bus::new();
        bus.write(0x00_2115, 0x80); // VMAIN: step after the high byte
        bus.write(0x00_2116, 0x34);
        bus.write(0x00_2117, 0x12);
        bus.write(0x00_2118, 0xAB);
        bus.write(0x00_2119, 0xCD);
        let vram = bus.ppu.vram();
        assert_eq!(vram[0x1234 * 2], 0xAB);
        assert_eq!(vram[0x1234 * 2 + 1], 0xCD);
    }

    #[test]
    fn write_only_ppu_register_reads_open_bus() {
        let mut bus = Bus::new();
        bus.write(0x00_2100, 0x0F);
        bus.write(0x00_0000, 0x55); // a WRAM write leaves 0x55 on the data bus
        assert_eq!(bus.read(0x00_2100), 0x55);
    }

    #[test]
    fn dma_b_writes_reach_the_ppu() {
        let mut bus = Bus::new();
        bus.dma_b_write(0x2118, 0xAB);
        assert_eq!(bus.ppu.vram()[0], 0xAB);
    }
}

#[cfg(test)]
mod hirom_routing_tests {
    use super::*;

    /// HiROM test image of `len` bytes. Byte i is (i >> 8) ^ (i >> 16), so each
    /// 64 KB bank has its own pattern. A valid HiROM header sits at $FFC0.
    fn hirom_test_rom(len: usize, sram_code: u8) -> Vec<u8> {
        let mut rom: Vec<u8> = (0..len as u32)
            .map(|i| ((i >> 8) as u8) ^ ((i >> 16) as u8))
            .collect();
        let h = 0xFFC0;
        rom[h..h + 0x15].copy_from_slice(&[b'H'; 0x15]);
        rom[h + 0x15] = 0x31; // HiROM board, FastROM
        rom[h + 0x17] = 0x0A; // 1 MB
        rom[h + 0x18] = sram_code;
        let checksum: u16 = 0x1234;
        rom[h + 0x1C..h + 0x1E].copy_from_slice(&(checksum ^ 0xFFFF).to_le_bytes());
        rom[h + 0x1E..h + 0x20].copy_from_slice(&checksum.to_le_bytes());
        rom[h + 0x3C..h + 0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom
    }

    #[test]
    fn hirom_image_is_selected_and_maps_c0_to_ff() {
        let mut bus = Bus::new();
        bus.load_rom(&hirom_test_rom(0x40000, 0x00));
        assert_eq!(bus.cart_header().map(|h| h.map_kind), Some(MapKind::HiRom));
        assert_eq!(bus.map_kind(), MapKind::HiRom);
        // $C1:8100 is file $18100 (pattern 0x81 ^ 1); $C2:8100 is file $28100 (0x81 ^ 2).
        assert_eq!(bus.peek(0xC1_8100), 0x80);
        assert_eq!(bus.peek(0xC2_8100), 0x83);
    }

    #[test]
    fn hirom_low_banks_mirror_the_upper_halves() {
        let mut bus = Bus::new();
        bus.load_rom(&hirom_test_rom(0x40000, 0x00));
        // $00:8100 and $80:8100 are file $8100; $01:8100 and $81:8100 are file $18100.
        assert_eq!(bus.peek(0x00_8100), 0x81);
        assert_eq!(bus.peek(0x80_8100), 0x81);
        assert_eq!(bus.peek(0x01_8100), 0x80);
        assert_eq!(bus.peek(0x81_8100), 0x80);
        // $40:0100 is the start of file bank 0.
        assert_eq!(bus.peek(0x40_0100), 0x01);
    }

    #[test]
    fn hirom_sram_is_banks_20_3f_and_a0_bf_at_6000() {
        let mut bus = Bus::new();
        bus.load_rom(&hirom_test_rom(0x40000, 0x03));
        assert_eq!(bus.sram().len(), 8 * 1024);
        bus.write(0x20_6010, 0x5A);
        assert_eq!(bus.peek(0x20_6010), 0x5A);
        assert_eq!(bus.peek(0xA0_6010), 0x5A);
        // Bank $70 is ROM under HiROM, so a write there changes nothing.
        bus.write(0x70_6010, 0xFF);
        assert_eq!(bus.sram()[0x10], 0x5A);
    }

    #[test]
    fn hirom_f0_banks_use_rom_timing() {
        let mut bus = Bus::new();
        bus.load_rom(&hirom_test_rom(0x40000, 0x00));
        let _ = bus.sysregs.write(crate::sysregs::MEMSEL, 0x01);
        let before = bus.clock;
        bus.read(0xF0_0000);
        assert_eq!(bus.clock - before, 6);
    }
}
