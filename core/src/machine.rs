//! The machine owns every component and drives the master clock.
//!
//! Milestone 1: `idle` is the only way to advance time, because there is no
//! CPU stepping yet. Events fire in order as the clock passes them.

use crate::bus::Bus;
use crate::cpu::Cpu;
use crate::scheduler::{EventKind, Scheduler};
use crate::state::{StateError, StateReader, StateWriter, STATE_MAGIC, STATE_VERSION};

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
        self.bus.load_rom(image);
        self.cpu.reset(&self.bus);
    }

    pub fn clock(&self) -> u64 {
        self.bus.clock
    }

    /// Advances the clock by `cycles` with no CPU activity, returning the events
    /// that fired as (scheduled_time, kind) pairs in firing order.
    pub fn idle(&mut self, cycles: u64) -> Vec<(u64, EventKind)> {
        let target = self.bus.clock + cycles;
        let mut fired = Vec::new();
        while let Some(due) = self.scheduler.next_due() {
            if due > target {
                break;
            }
            // Jump the clock to the event so it fires at its own time.
            self.bus.clock = self.bus.clock.max(due);
            if let Some(event) = self.scheduler.pop_due(self.bus.clock) {
                fired.push(event);
            }
        }
        self.bus.clock = target;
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

        let mut sched = StateWriter::new();
        self.scheduler.save(&mut sched);
        out.put_chunk(*b"SCHD", &sched.into_bytes());

        out.into_bytes()
    }

    /// Not transactional yet. A failed load can leave the machine partly updated.
    /// Fixing that needs a staging copy (see README, open questions).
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

        let mut cpu = input.get_chunk(*b"CPU ")?;
        self.cpu.load(&mut cpu)?;
        let mut bus = input.get_chunk(*b"BUS ")?;
        self.bus.load(&mut bus)?;
        let mut sched = input.get_chunk(*b"SCHD")?;
        self.scheduler.load(&mut sched)?;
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
}
