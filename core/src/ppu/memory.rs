//! Video memories: VRAM, CGRAM and OAM storage.
//!
//! Address rules (which word, which byte, when to step) live in `ppu/mod.rs`.
//! These types only hold bytes and index them.

/// 64 KB of VRAM, addressed by 15-bit word address.
pub const VRAM_BYTES: usize = 0x1_0000;
/// Word-address mask for VRAM (15 bits).
pub const VRAM_WORD_MASK: u16 = 0x7FFF;
/// 256 colours of two bytes each.
pub const CGRAM_BYTES: usize = 0x200;
/// 512-byte low table followed by the 32-byte high table.
pub const OAM_BYTES: usize = 0x220;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vram {
    bytes: Vec<u8>,
}

impl Default for Vram {
    fn default() -> Self {
        Vram {
            bytes: vec![0; VRAM_BYTES],
        }
    }
}

impl Vram {
    /// `high` selects the odd byte of the word.
    pub fn byte(&self, word: u16, high: bool) -> u8 {
        self.bytes[vram_index(word, high)]
    }

    pub fn set_byte(&mut self, word: u16, high: bool, value: u8) {
        let index = vram_index(word, high);
        self.bytes[index] = value;
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

fn vram_index(word: u16, high: bool) -> usize {
    usize::from(word & VRAM_WORD_MASK) * 2 + usize::from(high)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cgram {
    bytes: Vec<u8>,
}

impl Default for Cgram {
    fn default() -> Self {
        Cgram {
            bytes: vec![0; CGRAM_BYTES],
        }
    }
}

impl Cgram {
    pub fn byte(&self, colour: u8, high: bool) -> u8 {
        self.bytes[cgram_index(colour, high)]
    }

    pub fn set_byte(&mut self, colour: u8, high: bool, value: u8) {
        let index = cgram_index(colour, high);
        self.bytes[index] = value;
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

fn cgram_index(colour: u8, high: bool) -> usize {
    usize::from(colour) * 2 + usize::from(high)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Oam {
    bytes: Vec<u8>,
}

impl Default for Oam {
    fn default() -> Self {
        Oam {
            bytes: vec![0; OAM_BYTES],
        }
    }
}

impl Oam {
    /// `addr` is a byte address below `OAM_BYTES`.
    pub fn byte(&self, addr: usize) -> u8 {
        self.bytes[addr]
    }

    pub fn set_byte(&mut self, addr: usize, value: u8) {
        self.bytes[addr] = value;
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}
