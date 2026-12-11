//! PPU registers and video memory ports (milestone 7a).
//!
//! This step covers the CPU- and DMA-visible addresses $2100-$213F, except the
//! registers that need rendering or the H/V counters. Like `sysregs.rs` and
//! `dma.rs`, it has no bus or scheduler dependency. The bus routes addresses
//! here in milestone 7b. Mode 7 registers live in `mode7.rs` (milestone 7g-i).
//!
//! Every rule marked ASSUMPTION is also listed in RUST-NOTES.md.
pub mod colour;
pub mod memory;
pub mod mode7;
pub mod offset;
pub mod render;
pub mod sprites;

use crate::state::{StateError, StateReader, StateWriter};
use memory::{Cgram, Oam, Vram, OAM_BYTES, VRAM_WORD_MASK};
use mode7::Mode7;

pub const REG_FIRST: u16 = 0x2100;
/// Last write-only register ($2133).
pub const WRITE_REG_LAST: u16 = 0x2133;
pub const REG_LAST: u16 = 0x213F;
const WRITE_REG_COUNT: usize = 0x34;
/// The OAM low table ends here; the high table follows.
const LOW_TABLE_BYTES: usize = 0x200;

pub const INIDISP: u16 = 0x2100;
pub const OAMADDL: u16 = 0x2102;
pub const OAMADDH: u16 = 0x2103;
pub const OAMDATA: u16 = 0x2104;
pub const VMAIN: u16 = 0x2115;
pub const VMADDL: u16 = 0x2116;
pub const VMADDH: u16 = 0x2117;
pub const VMDATAL: u16 = 0x2118;
pub const VMDATAH: u16 = 0x2119;
pub const M7A: u16 = 0x211B;
pub const M7B: u16 = 0x211C;
pub const M7C: u16 = 0x211D;
pub const M7D: u16 = 0x211E;
pub const M7X: u16 = 0x211F;
pub const M7Y: u16 = 0x2120;
pub const CGADD: u16 = 0x2121;
pub const CGDATA: u16 = 0x2122;
pub const COLDATA: u16 = 0x2132;
pub const MPYL: u16 = 0x2134;
pub const MPYM: u16 = 0x2135;
pub const MPYH: u16 = 0x2136;
pub const OAMDATAREAD: u16 = 0x2138;
pub const CGDATAREAD: u16 = 0x213B;

pub const BG1HOFS: u16 = 0x210D;
pub const BG1VOFS: u16 = 0x210E;
/// Last BG scroll register ($2114, BG4VOFS).
pub const BG4VOFS: u16 = 0x2114;
/// BG1HOFS through BG4VOFS: eight write-twice scroll registers.
const SCROLL_REGS: usize = 8;
/// Scroll offsets are 10 bits. Storage keeps bits 8-10 as well, because the
/// next horizontal write reads them.
const SCROLL_MASK: u16 = 0x03FF;

fn reg_index(addr: u16) -> usize {
    usize::from(addr - REG_FIRST)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ppu {
    /// Last value written to each write-only register, $2100-$2133.
    regs: [u8; WRITE_REG_COUNT],
    vram: Vram,
    /// 15-bit VRAM word address.
    vram_addr: u16,
    cgram: Cgram,
    /// Colour index for CGDATA writes and CGDATAREAD.
    cgram_index: u8,
    /// Low byte of a CGDATA pair, waiting for its high byte.
    cgram_write_low: Option<u8>,
    /// True when the next CGDATAREAD returns the high byte.
    cgram_read_high: bool,
    oam: Oam,
    /// Byte address into OAM, always below OAM_BYTES.
    oam_addr: usize,
    /// Even low-table byte waiting for its odd partner.
    oam_low: Option<u8>,
    /// Mode 7 matrix, centre, offsets and the shared latch.
    m7: Mode7,
    /// Set by frame events: true from V-blank start until line 0.
    in_vblank: bool,
    /// STAT77 bit 6: more than 32 sprites on a line. Frame state.
    range_over: bool,
    /// STAT77 bit 7: more than 34 eight-pixel slices on a line. Frame state.
    time_over: bool,
    /// BG1HOFS..BG4VOFS as snes9x stores them: the full 16-bit value.
    scroll: [u16; SCROLL_REGS],
    /// Shared scroll latch (snes9x BGnxOFSbyte): the last byte written to
    /// any of $210D-$2114.
    scroll_latch: u8,
    /// Sub-screen backdrop colour from COLDATA, BGR555. Each write changes only
    /// the channels it selects, so this is state, not the last value written.
    fixed_colour: u16,
    /// 512x224 framebuffer, one little-endian BGR555 word per output column.
    /// 256-wide lines are pixel-doubled.
    /// Not saved: it is redrawn every line, and would add 112 KB per state.
    fb: Vec<u8>,
}

impl Default for Ppu {
    fn default() -> Self {
        let mut regs = [0u8; WRITE_REG_COUNT];
        // ASSUMPTION: power-on leaves INIDISP in forced blank ($80).
        regs[reg_index(INIDISP)] = 0x80;
        Ppu {
            regs,
            vram: Vram::default(),
            vram_addr: 0,
            cgram: Cgram::default(),
            cgram_index: 0,
            cgram_write_low: None,
            cgram_read_high: false,
            oam: Oam::default(),
            oam_addr: 0,
            oam_low: None,
            m7: Mode7::default(),
            in_vblank: false,
            range_over: false,
            time_over: false,
            scroll: [0; SCROLL_REGS],
            scroll_latch: 0,
            fb: vec![0; render::FB_BYTES],
            fixed_colour: 0,
        }
    }
}

impl Ppu {
    /// True for every address this module decodes.
    pub fn owns(addr: u16) -> bool {
        (REG_FIRST..=REG_LAST).contains(&addr)
    }

    /// CPU or DMA write. Writes to unknown addresses are ignored.
    pub fn write(&mut self, addr: u16, value: u8) {
        if (REG_FIRST..=WRITE_REG_LAST).contains(&addr) {
            self.regs[reg_index(addr)] = value;
            if (BG1HOFS..=BG4VOFS).contains(&addr) {
                if addr == BG1HOFS || addr == BG1VOFS {
                    self.m7.write_offset(addr, value);
                }
                self.write_scroll(addr, value);
                return;
            }
        }
        match addr {
            OAMADDL => self.set_oam_low(value),
            OAMADDH => self.set_oam_high(value),
            OAMDATA => self.write_oam_data(value),
            VMADDL => self.set_vram_low(value),
            VMADDH => self.set_vram_high(value),
            VMDATAL => self.write_vram(false, value),
            VMDATAH => self.write_vram(true, value),
            M7A..=M7Y => self.m7.write_matrix(addr, value),
            CGADD => {
                self.cgram_index = value;
                self.cgram_write_low = None;
                self.cgram_read_high = false;
            }
            CGDATA => self.write_cgram(value),
            COLDATA => self.fixed_colour = colour::apply_coldata(self.fixed_colour, value),
            _ => {}
        }
    }

    /// Side-effect-free read. `None` means open bus for the bus to fill in.
    pub fn peek(&self, addr: u16) -> Option<u8> {
        let product = self.m7.product().to_le_bytes();
        match addr {
            MPYL => Some(product[0]),
            MPYM => Some(product[1]),
            MPYH => Some(product[2]),
            OAMDATAREAD => Some(self.oam.byte(self.oam_addr)),
            CGDATAREAD => Some(self.cgram_read_byte()),
            _ => None,
        }
    }

    /// CPU or DMA read. Advances the port state the read consumes.
    pub fn read(&mut self, addr: u16) -> Option<u8> {
        let value = self.peek(addr)?;
        match addr {
            OAMDATAREAD => self.oam_addr = (self.oam_addr + 1) % OAM_BYTES,
            CGDATAREAD => self.advance_cgram_read(),
            _ => {}
        }
        Some(value)
    }

    pub fn vram(&self) -> &[u8] {
        self.vram.as_slice()
    }

    pub fn cgram(&self) -> &[u8] {
        self.cgram.as_slice()
    }

    pub fn oam(&self) -> &[u8] {
        self.oam.as_slice()
    }

    /// Last value written to a write-only register ($2100-$2133), for
    /// inspection. None outside that range. Does not change state.
    pub fn register(&self, addr: u16) -> Option<u8> {
        if (REG_FIRST..=WRITE_REG_LAST).contains(&addr) {
            Some(self.reg(addr))
        } else {
            None
        }
    }

    /// The eight scroll values, BG1HOFS to BG4VOFS, in register order.
    pub fn scroll_values(&self) -> [u16; SCROLL_REGS] {
        self.scroll.map(|value| value & SCROLL_MASK)
    }

    pub fn vram_address(&self) -> u16 {
        self.vram_addr
    }

    pub fn oam_address(&self) -> usize {
        self.oam_addr
    }

    /// VRAM and OAM take writes only in V-blank or forced blank.
    fn writes_allowed(&self) -> bool {
        self.in_vblank || (self.reg(INIDISP) & 0x80) != 0
    }

    /// Scroll registers share one latch: the last byte written to any of
    /// $210D-$2114 (snes9x BGnxOFSbyte, ppu.cpp L462-504).
    /// Horizontal ($210D, $210F, $2111, $2113): bits 3-7 from the latch and
    /// bits 8-10 of the register's old value in bits 0-2.
    /// Vertical ($210E, $2110, $2112, $2114): the latch is the low byte.
    fn write_scroll(&mut self, addr: u16, value: u8) {
        let slot = usize::from(addr - BG1HOFS);
        let high = u16::from(value) << 8;
        self.scroll[slot] = if slot.is_multiple_of(2) {
            high | u16::from(self.scroll_latch & !0x07) | ((self.scroll[slot] >> 8) & 0x07)
        } else {
            high | u16::from(self.scroll_latch)
        };
        self.scroll_latch = value;
    }

    fn reg(&self, addr: u16) -> u8 {
        self.regs[reg_index(addr)]
    }

    fn set_oam_low(&mut self, value: u8) {
        self.oam_addr = ((self.oam_addr & 0x200) | (usize::from(value) << 1)) % OAM_BYTES;
        self.oam_low = None;
    }

    fn set_oam_high(&mut self, value: u8) {
        self.oam_addr = ((self.oam_addr & 0x1FE) | (usize::from(value & 0x01) << 9)) % OAM_BYTES;
        self.oam_low = None;
    }

    fn write_oam_data(&mut self, value: u8) {
        // ASSUMPTION: a blocked write changes nothing, not even the address.
        if !self.writes_allowed() {
            return;
        }
        let addr = self.oam_addr;
        if addr < LOW_TABLE_BYTES {
            if addr.is_multiple_of(2) {
                // ASSUMPTION: even low-table bytes wait for their odd partner.
                self.oam_low = Some(value);
            } else {
                if let Some(low) = self.oam_low.take() {
                    self.oam.set_byte(addr - 1, low);
                }
                self.oam.set_byte(addr, value);
            }
        } else {
            self.oam.set_byte(addr, value);
        }
        self.oam_addr = (addr + 1) % OAM_BYTES;
    }

    fn set_vram_low(&mut self, value: u8) {
        self.vram_addr = (self.vram_addr & 0xFF00) | u16::from(value);
    }

    fn set_vram_high(&mut self, value: u8) {
        self.vram_addr = (self.vram_addr & 0x00FF) | (u16::from(value & 0x7F) << 8);
    }

    /// VMAIN bit 7. ASSUMPTION: 0 = step after the low write.
    fn vram_increments_on_high(&self) -> bool {
        (self.reg(VMAIN) & 0x80) != 0
    }

    /// VMAIN bits 1-0: 1, 32, or 128 words.
    fn vram_step(&self) -> u16 {
        match self.reg(VMAIN) & 0x03 {
            0 => 1,
            1 => 32,
            _ => 128,
        }
    }

    fn write_vram(&mut self, high: bool, value: u8) {
        // ASSUMPTION: a blocked write changes nothing, not even the address.
        if !self.writes_allowed() {
            return;
        }
        self.vram.set_byte(self.vram_addr, high, value);
        if self.vram_increments_on_high() == high {
            self.vram_addr = self.vram_addr.wrapping_add(self.vram_step()) & VRAM_WORD_MASK;
        }
    }

    fn write_cgram(&mut self, value: u8) {
        match self.cgram_write_low.take() {
            Some(low) => {
                self.cgram.set_byte(self.cgram_index, false, low);
                // Bit 15 of a colour is unused, so it is stored as 0.
                self.cgram.set_byte(self.cgram_index, true, value & 0x7F);
                self.cgram_index = self.cgram_index.wrapping_add(1);
            }
            None => self.cgram_write_low = Some(value),
        }
    }

    fn cgram_read_byte(&self) -> u8 {
        if self.cgram_read_high {
            // ASSUMPTION: bit 7 of the high byte reads as 0, not open bus.
            self.cgram.byte(self.cgram_index, true) & 0x7F
        } else {
            self.cgram.byte(self.cgram_index, false)
        }
    }

    fn advance_cgram_read(&mut self) {
        if self.cgram_read_high {
            self.cgram_read_high = false;
            self.cgram_index = self.cgram_index.wrapping_add(1);
        } else {
            self.cgram_read_high = true;
        }
    }

    /// Writes a state chunk body. The machine adds the chunk tag.
    pub fn save(&self, w: &mut StateWriter) {
        write_from(w, &self.regs);
        w.put_u16(self.vram_addr);
        write_from(w, self.vram.as_slice());
        w.put_u8(self.cgram_index);
        put_opt(w, self.cgram_write_low);
        w.put_bool(self.cgram_read_high);
        write_from(w, self.cgram.as_slice());
        w.put_u16(self.oam_addr as u16);
        put_opt(w, self.oam_low);
        write_from(w, self.oam.as_slice());
        self.m7.save(w);
        w.put_bool(self.in_vblank);
        w.put_bool(self.range_over);
        w.put_bool(self.time_over);
        for value in &self.scroll {
            w.put_u16(*value);
        }
        w.put_u8(self.scroll_latch);
        w.put_u16(self.fixed_colour);
    }

    pub fn parse(r: &mut StateReader) -> Result<Self, StateError> {
        let mut ppu = Ppu::default();
        read_into(r, &mut ppu.regs)?;
        ppu.vram_addr = r.get_u16()?;
        if ppu.vram_addr > VRAM_WORD_MASK {
            return Err(StateError::BadValue);
        }
        read_into(r, ppu.vram.bytes_mut())?;
        ppu.cgram_index = r.get_u8()?;
        ppu.cgram_write_low = get_opt(r)?;
        ppu.cgram_read_high = r.get_bool()?;
        read_into(r, ppu.cgram.bytes_mut())?;
        ppu.oam_addr = usize::from(r.get_u16()?);
        if ppu.oam_addr >= OAM_BYTES {
            return Err(StateError::BadValue);
        }
        ppu.oam_low = get_opt(r)?;
        read_into(r, ppu.oam.bytes_mut())?;
        ppu.m7 = Mode7::parse(r)?;
        ppu.in_vblank = r.get_bool()?;
        ppu.range_over = r.get_bool()?;
        ppu.time_over = r.get_bool()?;
        for value in &mut ppu.scroll {
            *value = r.get_u16()?;
        }
        ppu.scroll_latch = r.get_u8()?;
        ppu.fixed_colour = r.get_u16()?;
        if (ppu.fixed_colour & 0x8000) != 0 {
            return Err(StateError::BadValue);
        }
        Ok(ppu)
    }
}

fn write_from(w: &mut StateWriter, bytes: &[u8]) {
    for &byte in bytes {
        w.put_u8(byte);
    }
}

fn read_into(r: &mut StateReader, out: &mut [u8]) -> Result<(), StateError> {
    for slot in out.iter_mut() {
        *slot = r.get_u8()?;
    }
    Ok(())
}

fn put_opt(w: &mut StateWriter, value: Option<u8>) {
    w.put_bool(value.is_some());
    w.put_u8(value.unwrap_or(0));
}

fn get_opt(r: &mut StateReader) -> Result<Option<u8>, StateError> {
    let present = r.get_bool()?;
    let value = r.get_u8()?;
    Ok(present.then_some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inidisp_powers_on_in_forced_blank_and_stores_writes() {
        let mut p = Ppu::default();
        assert_eq!(p.reg(INIDISP), 0x80);
        p.write(INIDISP, 0x0F);
        assert_eq!(p.reg(INIDISP), 0x0F);
    }

    #[test]
    fn write_only_and_deferred_reads_are_open_bus() {
        let p = Ppu::default();
        for addr in REG_FIRST..=WRITE_REG_LAST {
            assert_eq!(p.peek(addr), None, "write-only ${addr:04X} read a value");
        }
        for addr in [0x2137, 0x2139, 0x213A, 0x213C, 0x213D, 0x213E, 0x213F] {
            assert_eq!(
                p.peek(addr),
                None,
                "deferred read ${addr:04X} should be open bus"
            );
        }
    }

    #[test]
    fn vram_low_writes_increment_when_vmain_bit_7_is_clear() {
        let mut p = Ppu::default();
        p.write(VMAIN, 0x00);
        p.write(VMADDL, 0x10);
        p.write(VMADDH, 0x00);
        p.write(VMDATAL, 0xAB);
        assert_eq!(p.vram()[0x20], 0xAB);
        assert_eq!(p.vram_address(), 0x11);
        p.write(VMDATAL, 0xCD);
        assert_eq!(p.vram()[0x22], 0xCD);
        assert_eq!(p.vram_address(), 0x12);
    }

    #[test]
    fn vram_high_writes_increment_when_vmain_bit_7_is_set() {
        let mut p = Ppu::default();
        p.write(VMAIN, 0x80);
        p.write(VMADDL, 0x10);
        p.write(VMADDH, 0x00);
        p.write(VMDATAL, 0xAB);
        assert_eq!(p.vram_address(), 0x10);
        p.write(VMDATAH, 0xCD);
        assert_eq!(p.vram()[0x21], 0xCD);
        assert_eq!(p.vram_address(), 0x11);
    }

    #[test]
    fn vram_step_follows_vmain_bits_1_and_0() {
        for (vmain, step) in [(0x80u8, 1u16), (0x81, 32), (0x82, 128), (0x83, 128)] {
            let mut p = Ppu::default();
            p.write(VMAIN, vmain);
            p.write(VMADDL, 0);
            p.write(VMADDH, 0);
            p.write(VMDATAH, 0x55);
            assert_eq!(p.vram_address(), step, "VMAIN ${vmain:02X}");
        }
    }

    #[test]
    fn vram_address_is_15_bits_and_wraps() {
        let mut p = Ppu::default();
        p.write(VMAIN, 0x80);
        p.write(VMADDL, 0xFF);
        p.write(VMADDH, 0xFF);
        assert_eq!(p.vram_address(), 0x7FFF);
        p.write(VMDATAH, 0x01);
        assert_eq!(p.vram()[0xFFFF], 0x01);
        assert_eq!(p.vram_address(), 0);
    }

    #[test]
    fn cgram_writes_pair_low_then_high_and_mask_bit_15() {
        let mut p = Ppu::default();
        p.write(CGADD, 5);
        p.write(CGDATA, 0x1F);
        p.write(CGDATA, 0xFF);
        assert_eq!(p.cgram()[10], 0x1F);
        assert_eq!(p.cgram()[11], 0x7F);
        assert_eq!(p.cgram_index, 6);
    }

    #[test]
    fn cgram_reads_return_low_then_high_and_advance() {
        let mut p = Ppu::default();
        p.write(CGADD, 5);
        p.write(CGDATA, 0x1F);
        p.write(CGDATA, 0x2A);
        p.write(CGADD, 5);
        assert_eq!(p.read(CGDATAREAD), Some(0x1F));
        assert_eq!(p.read(CGDATAREAD), Some(0x2A));
        assert_eq!(p.read(CGDATAREAD), Some(0x00));
    }

    #[test]
    fn oam_low_table_bytes_are_committed_in_pairs() {
        let mut p = Ppu::default();
        p.write(OAMADDL, 0x00);
        p.write(OAMDATA, 0x11);
        assert_eq!(p.oam()[0], 0);
        assert_eq!(p.oam_address(), 1);
        p.write(OAMDATA, 0x22);
        assert_eq!(p.oam()[0], 0x11);
        assert_eq!(p.oam()[1], 0x22);
        assert_eq!(p.oam_address(), 2);
    }

    #[test]
    fn oam_high_table_bytes_are_written_directly() {
        let mut p = Ppu::default();
        p.write(OAMADDH, 0x01);
        p.write(OAMADDL, 0x00);
        assert_eq!(p.oam_address(), 0x200);
        p.write(OAMDATA, 0x33);
        assert_eq!(p.oam()[0x200], 0x33);
    }

    #[test]
    fn oam_reads_return_bytes_and_advance() {
        let mut p = Ppu::default();
        p.write(OAMADDL, 0x00);
        p.write(OAMDATA, 0x11);
        p.write(OAMDATA, 0x22);
        p.write(OAMADDL, 0x00);
        assert_eq!(p.read(OAMDATAREAD), Some(0x11));
        assert_eq!(p.read(OAMDATAREAD), Some(0x22));
    }

    #[test]
    fn multiply_is_a_signed_24_bit_product() {
        let mut p = Ppu::default();
        p.write(M7A, 0x34);
        p.write(M7A, 0x12);
        p.write(M7B, 0x02);
        assert_eq!(p.peek(MPYL), Some(0x68));
        assert_eq!(p.peek(MPYM), Some(0x24));
        assert_eq!(p.peek(MPYH), Some(0x00));
    }

    #[test]
    fn multiply_handles_negative_operands() {
        let mut p = Ppu::default();
        p.write(M7A, 0xFE);
        p.write(M7A, 0xFF);
        p.write(M7B, 0x03);
        // -2 * 3 = -6, which is 0xFFFFFA as a 24-bit value.
        assert_eq!(p.peek(MPYL), Some(0xFA));
        assert_eq!(p.peek(MPYM), Some(0xFF));
        assert_eq!(p.peek(MPYH), Some(0xFF));
    }

    #[test]
    fn mode7_registers_are_routed_through_the_ppu() {
        let mut p = Ppu::default();
        p.write(M7A, 0x03);
        p.write(M7A, 0x00);
        p.write(M7B, 0x02);
        assert_eq!(p.peek(MPYL), Some(0x06));
        // A BG1HOFS write sets the shared latch, so the next M7A low byte is 0x55.
        p.write(BG1HOFS, 0x55);
        p.write(M7A, 0x01);
        // A = 0x0155 and B's high byte is 2, so the product is 0x02AA.
        assert_eq!(p.peek(MPYL), Some(0xAA));
        assert_eq!(p.peek(MPYM), Some(0x02));
    }

    #[test]
    fn ppu_state_round_trips() {
        let mut p = Ppu::default();
        p.write(VMAIN, 0x81);
        p.write(VMADDL, 0x34);
        p.write(VMADDH, 0x12);
        p.write(VMDATAL, 0xAB);
        p.write(CGADD, 5);
        p.write(CGDATA, 0x1F); // leaves a low byte pending
        p.write(OAMADDL, 0x00);
        p.write(OAMDATA, 0x11); // leaves an even low-table byte pending
        p.write(M7A, 0x34);
        p.write(M7A, 0x12);
        p.write(M7B, 0xFD);
        p.write(COLDATA, 0xA5);
        let mut w = StateWriter::new();
        p.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let loaded = match Ppu::parse(&mut r) {
            Ok(ppu) => ppu,
            Err(_) => panic!("saved PPU state should parse"),
        };
        assert_eq!(loaded, p);
    }
}

#[cfg(test)]
mod register_view_tests {
    use super::*;

    #[test]
    fn register_view_reports_write_only_registers_only() {
        let mut p = Ppu::default();
        assert_eq!(p.register(INIDISP), Some(0x80));
        p.write(0x212C, 0x11);
        assert_eq!(p.register(0x212C), Some(0x11));
        assert_eq!(p.register(0x2134), None);
        assert_eq!(p.register(0x2137), None);
    }

    #[test]
    fn scroll_view_reports_combined_values() {
        let mut p = Ppu::default();
        p.write(BG1HOFS, 0x34);
        p.write(BG1HOFS, 0x01);
        assert_eq!(p.scroll_values()[0], 0x134);
    }
}

#[cfg(test)]
mod scroll_latch_tests {
    use super::*;

    #[test]
    fn scroll_writes_share_one_latch_across_all_registers() {
        let mut p = Ppu::default();
        p.write(BG1HOFS, 0x34); // horizontal: 0x3400, latch $34
        p.write(BG1VOFS, 0x01); // vertical: 0x0100 | $34 = 0x0134, latch $01
        p.write(0x210F, 0x02); // horizontal: 0x0200, latch $01 has no bits 3-7
        assert_eq!(p.scroll[0], 0x3400);
        assert_eq!(p.scroll[1], 0x0134);
        assert_eq!(p.scroll[2], 0x0200);
        assert_eq!(p.scroll_latch, 0x02);
    }

    #[test]
    fn horizontal_write_takes_low_bits_from_old_bits_8_to_10() {
        let mut p = Ppu::default();
        p.write(BG1HOFS, 0x05); // 0x0500, latch $05
        p.write(BG1HOFS, 0x00); // low three bits come from old bits 8-10 (5)
        assert_eq!(p.scroll_values()[0], 0x0005);
    }

    #[test]
    fn scroll_values_report_only_the_ten_offset_bits() {
        let mut p = Ppu::default();
        p.write(BG1HOFS, 0xFF); // 0xFF00
        p.write(BG1HOFS, 0xFF); // 0xFF00 | 0xF8 | 7 = 0xFFFF stored
        assert_eq!(p.scroll[0], 0xFFFF);
        assert_eq!(p.scroll_values()[0], 0x03FF);
    }
}
