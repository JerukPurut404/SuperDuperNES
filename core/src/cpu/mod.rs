//! 65C816 processor.
//!
//! Milestone 1: register file and reset only. Opcode execution arrives in the
//! next milestones, in the order addressing modes -> arithmetic -> opcode families.

pub mod access;
pub mod addressing;
pub mod arithmetic;
pub mod instructions;
pub mod registers;
use crate::bus::Bus;
use crate::state::{StateError, StateReader, StateWriter};
pub use registers::Registers;

/// The 65C816 always boots in emulation mode and reads its PC from here.
const RESET_VECTOR: u32 = 0x00_FFFC;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cpu {
    pub regs: Registers,
}

impl Cpu {
    pub fn power_on() -> Self {
        Self {
            regs: Registers::power_on(),
        }
    }

    /// Resets the registers and loads PC from the reset vector.
    /// Takes `&Bus` because it only reads, and it does not charge clock cycles.
    pub fn reset(&mut self, bus: &Bus) {
        self.regs = Registers::power_on();
        self.regs.pc = bus.peek_u16(RESET_VECTOR);
    }

    pub fn save(&self, out: &mut StateWriter) {
        self.regs.save(out);
    }

    pub fn load(&mut self, input: &mut StateReader) -> Result<(), StateError> {
        self.regs.load(input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_reads_emulation_vector() {
        let mut rom = vec![0u8; 0x10000];
        rom[0x7FFC] = 0x34; // $00:FFFC lives at ROM index $7FFC in LoROM
        rom[0x7FFD] = 0x12;
        let mut bus = Bus::new();
        bus.load_rom(&rom);

        let mut cpu = Cpu::power_on();
        cpu.reset(&bus);
        assert_eq!(cpu.regs.pc, 0x1234);
        assert!(cpu.regs.flag_e);
        assert_eq!(bus.clock, 0);
    }
}
