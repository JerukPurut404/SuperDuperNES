//! The machine owns every component and drives the master clock.
//!
//! Time moves in two ways: CPU accesses (see cpu/access.rs) and `idle`, which
//! jumps the clock forward and runs due events with no CPU activity. Both use
//! the same event handlers.
//!
//! Save states load in two phases. Every chunk is first decoded into staging
//! values. Only when all of them succeed are the live components replaced, so
//! a bad state never leaves the machine half-loaded.

use crate::apu::Apu;
use crate::bus::Bus;
use crate::cpu::instructions::Unimplemented;
use crate::cpu::Cpu;
use crate::ppu::Ppu;
use crate::scheduler::{EventKind, Scheduler};
use crate::state::{StateError, StateReader, StateWriter, STATE_MAGIC, STATE_VERSION};
use crate::sysregs::SysRegs;

pub struct Machine {
    pub cpu: Cpu,
    pub bus: Bus,
    pub scheduler: Scheduler,
}

impl Machine {
    pub fn new() -> Self {
        let mut machine = Self {
            cpu: Cpu::power_on(),
            bus: Bus::new(),
            scheduler: Scheduler::default(),
        };
        // Borrows two different fields, which Rust allows.
        machine.cpu.reset(&machine.bus);
        machine
    }

    pub fn load_rom(&mut self, image: &[u8]) {
        // Remember whether the frontend had video running, so a reload keeps it running.
        let video_was_running = self
            .scheduler
            .contains(crate::scheduler::EventKind::ScanlineStart);
        self.bus.load_rom(image);
        self.cpu.reset(&self.bus);
        // Drop every event from the previous ROM, including NMI and IRQ events
        // that would otherwise fire into the new program.
        self.scheduler = crate::scheduler::Scheduler::default();
        if video_was_running {
            self.start_video();
        }
    }

    pub fn clock(&self) -> u64 {
        self.bus.clock
    }
    /// Sets the controller state for pad `pad` (0–3). The value reaches the
    /// JOYn registers at the start of the next V-blank, if auto-joypad is on.
    /// Returns false when `pad` is out of range.
    pub fn set_buttons(&mut self, pad: usize, bits: u16) -> bool {
        if pad >= 4 {
            return false;
        }
        self.bus.sysregs.set_buttons(pad, bits);
        true
    }

    /// Marks serial pad `pad` (0 = the $4016 port, 1 = the $4017 port) as plugged
    /// in or empty. Returns false when `pad` is out of range.
    pub fn set_pad_connected(&mut self, pad: usize, connected: bool) -> bool {
        self.bus.sysregs.set_pad_connected(pad, connected)
    }

    /// Runs CPU instructions until the master clock reaches `target`. Returns
    /// the number of clocks run. The last instruction can finish past `target`,
    /// so the clock may overshoot by up to one instruction.
    /// A `$420B` write runs its DMA inside that one instruction, so the
    /// overshoot can be as long as the DMA. Callers should pass
    /// absolute targets (for example, `frame_start + FRAME_CLOCKS`) so the
    /// overshoot does not add up across calls.
    pub fn run_until(&mut self, target: u64) -> Result<u64, Unimplemented> {
        let start = self.clock();
        while self.clock() < target {
            let before = self.clock();
            self.step()?;
            debug_assert!(self.clock() > before, "step must advance the clock");
        }
        Ok(self.clock() - start)
    }

    /// Advances the clock by `cycles` with no CPU activity. Returns the events
    /// that fired as (scheduled_time, kind) pairs in firing order. Each event's
    /// handler runs at its own time, the same as during CPU accesses.
    pub fn idle(&mut self, cycles: u64) -> Vec<(u64, EventKind)> {
        let target = self.bus.clock + cycles;
        let mut fired = Vec::new();
        while let Some(due) = self.scheduler.next_due() {
            if due > target {
                break;
            }
            // Jump the clock to the event so it fires at its own time.
            self.bus.clock = self.bus.clock.max(due);
            if let Some((at, kind)) = self.scheduler.pop_due(self.bus.clock) {
                self.on_event(at, kind);
                fired.push((at, kind));
            }
        }
        // A handler may have charged time past `target` (HDMA does). Keep it.
        // The clock must never move backwards.
        self.bus.clock = self.bus.clock.max(target);
        fired
    }

    pub fn save_state(&self) -> Vec<u8> {
        let mut out = StateWriter::new();
        out.put_bytes(STATE_MAGIC);
        out.put_u32(STATE_VERSION);

        let mut cpu = StateWriter::new();
        self.cpu.save(&mut cpu);
        out.put_chunk(*b"CPU ", &cpu.into_bytes());

        let mut bus = StateWriter::new();
        self.bus.save(&mut bus);
        out.put_chunk(*b"BUS ", &bus.into_bytes());

        let mut sys = StateWriter::new();
        self.bus.sysregs.save(&mut sys);
        out.put_chunk(*b"SREG", &sys.into_bytes());

        let mut dma = StateWriter::new();
        self.bus.dma.save(&mut dma);
        out.put_chunk(*b"DMA ", &dma.into_bytes());

        let mut ppu = StateWriter::new();
        self.bus.ppu.save(&mut ppu);
        out.put_chunk(*b"PPU ", &ppu.into_bytes());

        let mut apu = StateWriter::new();
        self.bus.apu.save(&mut apu);
        out.put_chunk(*b"APU ", &apu.into_bytes());

        let mut sched = StateWriter::new();
        self.scheduler.save(&mut sched);
        out.put_chunk(*b"SCHD", &sched.into_bytes());

        out.into_bytes()
    }

    /// Loads a save state. If this returns an error, the machine is unchanged.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let mut input = StateReader::new(data.to_vec());
        let magic = input.get_bytes(STATE_MAGIC.len())?;
        if magic[..] != STATE_MAGIC[..] {
            return Err(StateError::InvalidMagic);
        }
        let version = input.get_u32()?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion(version));
        }

        // Phase 1: decode everything into staging values. `self` is not touched.
        // Any `?` here returns early, and the machine keeps its old state.
        let mut cpu_in = input.get_chunk(*b"CPU ")?;
        let mut cpu = Cpu::power_on();
        cpu.load(&mut cpu_in)?;

        let mut bus_in = input.get_chunk(*b"BUS ")?;
        let bus = self.bus.parse_state(&mut bus_in)?;

        let mut sys_in = input.get_chunk(*b"SREG")?;
        let sysregs = SysRegs::parse(&mut sys_in)?;

        let mut dma_in = input.get_chunk(*b"DMA ")?;
        let dma = crate::dma::Dma::parse(&mut dma_in)?;

        let mut ppu_in = input.get_chunk(*b"PPU ")?;
        let ppu = Ppu::parse(&mut ppu_in)?;

        let mut apu_in = input.get_chunk(*b"APU ")?;
        let apu = Apu::parse(&mut apu_in)?;

        let mut sched_in = input.get_chunk(*b"SCHD")?;
        let mut scheduler = Scheduler::default();
        scheduler.load(&mut sched_in)?;

        // Phase 2: commit. Nothing below returns an error.
        self.cpu = cpu;
        self.bus.commit_state(bus);
        self.bus.sysregs = sysregs;
        self.bus.dma = dma;
        self.bus.ppu = ppu;
        self.bus.apu = apu;
        self.scheduler = scheduler;
        Ok(())
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{LINE_CLOCKS, VBLANK_LINE};
    use crate::sysregs::RDNMI;

    #[test]
    fn idle_fires_events_at_their_own_time() {
        let mut m = Machine::new();
        m.scheduler.schedule(20, EventKind::Hblank);
        assert!(m.idle(10).is_empty());
        assert_eq!(m.clock(), 10);
        assert_eq!(m.idle(10), vec![(20, EventKind::Hblank)]);
        assert_eq!(m.clock(), 20);
    }

    #[test]
    fn save_and_load_round_trip() {
        let mut a = Machine::new();
        a.bus.write(0x7E_1000, 0x42);
        a.idle(777);
        let blob = a.save_state();

        let mut b = Machine::new();
        b.load_state(&blob).expect("load should succeed");
        assert_eq!(b.bus.peek(0x7E_1000), 0x42);
        assert_eq!(b.clock(), a.clock());
        assert_eq!(b.save_state(), blob);
    }

    #[test]
    fn load_rejects_bad_magic() {
        let mut m = Machine::new();
        let result = m.load_state(b"NOTASTATE_AT_ALL_______");
        assert_eq!(result, Err(StateError::InvalidMagic));
    }

    #[test]
    fn load_rejects_a_different_rom_of_the_same_size() {
        let mut a = Machine::new();
        a.load_rom(&vec![0x11; 0x8000]);
        let blob = a.save_state();

        let mut b = Machine::new();
        b.load_rom(&vec![0x22; 0x8000]);
        assert_eq!(b.load_state(&blob), Err(StateError::RomMismatch));
    }

    #[test]
    fn failed_load_leaves_machine_unchanged() {
        let mut source = Machine::new();
        source.bus.write(0x7E_0042, 0x99);
        source.idle(1234);
        let blob = source.save_state();
        // Cut the last byte of the scheduler chunk. The earlier chunks still
        // parse, so this checks that nothing is applied on failure.
        let truncated = &blob[..blob.len() - 1];

        let mut target = Machine::new();
        target.bus.write(0x7E_0042, 0x11);
        target.idle(55);
        let before = target.save_state();

        assert_eq!(target.load_state(truncated), Err(StateError::Truncated));
        assert_eq!(target.save_state(), before);
    }

    #[test]
    fn frame_clock_and_registers_survive_a_save() {
        let mut a = Machine::new();
        a.write(0x00_4200, 0x80); // NMI enable
        a.start_video();
        a.idle(u64::from(VBLANK_LINE) * LINE_CLOCKS + 10);
        let blob = a.save_state();

        let mut b = Machine::new();
        b.load_state(&blob).expect("load should succeed");
        assert_ne!(b.bus.peek(u32::from(RDNMI)) & 0x80, 0);
        assert_eq!(b.save_state(), blob);
    }
}

#[cfg(test)]
mod load_rom_tests {
    use super::*;
    use crate::scheduler::EventKind;

    #[test]
    fn load_rom_clears_events_left_from_the_previous_rom() {
        let mut m = Machine::new();
        m.start_video();
        m.scheduler.schedule(10_000_000, EventKind::Nmi);
        m.load_rom(&[0xEA; 0x8000]);
        assert!(!m.scheduler.contains(EventKind::Nmi));
    }

    #[test]
    fn load_rom_keeps_video_running_when_it_was_running() {
        let mut m = Machine::new();
        m.start_video();
        m.load_rom(&[0xEA; 0x8000]);
        assert!(m.scheduler.contains(EventKind::ScanlineStart));
    }

    #[test]
    fn load_rom_does_not_start_video_when_it_was_off() {
        let mut m = Machine::new();
        m.load_rom(&[0xEA; 0x8000]);
        assert!(!m.scheduler.contains(EventKind::ScanlineStart));
    }

    #[test]
    fn load_rom_zeroes_wram() {
        let mut m = Machine::new();
        m.bus.write(0x7E_0000, 0x55);
        m.load_rom(&[0xEA; 0x8000]);
        assert_eq!(m.bus.peek(0x7E_0000), 0);
    }
}
