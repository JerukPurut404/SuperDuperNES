//! 65C816 processor.
//!
//! Registers, reset, and the halt and interrupt-pending state that the
//! instruction step loop checks. Opcode execution lives in `instructions/`.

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
    /// Set by WAI. Cleared when an NMI or IRQ is latched.
    pub waiting: bool,
    /// Set by STP. Only reset clears it.
    pub stopped: bool,
    /// Latched by the NMI event. Cleared when the NMI is taken.
    pub nmi_pending: bool,
    /// Latched by the IRQ event. Cleared when taken. Stays set while I is set.
    pub irq_pending: bool,
}

impl Cpu {
    pub fn power_on() -> Self {
        Self {
            regs: Registers::power_on(),
            waiting: false,
            stopped: false,
            nmi_pending: false,
            irq_pending: false,
        }
    }

    /// Resets everything, then loads PC from the reset vector.
    /// Takes `&Bus` because it only reads, and it does not charge clock cycles.
    pub fn reset(&mut self, bus: &Bus) {
        *self = Self::power_on();
        self.regs.pc = bus.peek_u16(RESET_VECTOR);
    }

    pub fn save(&self, out: &mut StateWriter) {
        self.regs.save(out);
        out.put_bool(self.waiting);
        out.put_bool(self.stopped);
        out.put_bool(self.nmi_pending);
        out.put_bool(self.irq_pending);
    }

    pub fn load(&mut self, input: &mut StateReader) -> Result<(), StateError> {
        // Parse everything into locals first, so a failed read changes nothing.
        let mut regs = self.regs;
        regs.load(input)?;
        let waiting = input.get_bool()?;
        let stopped = input.get_bool()?;
        let nmi_pending = input.get_bool()?;
        let irq_pending = input.get_bool()?;
        self.regs = regs;
        self.waiting = waiting;
        self.stopped = stopped;
        self.nmi_pending = nmi_pending;
        self.irq_pending = irq_pending;
        Ok(())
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
