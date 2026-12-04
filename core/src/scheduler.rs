//! Master-clock event queue.
//!
//! Events are (time, sequence, kind) tuples in a min-heap. Earlier times pop
//! first. Equal times pop in the order they were scheduled. That makes runs
//! reproducible, which rewind depends on.

use crate::state::{StateError, StateReader, StateWriter};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum EventKind {
    ScanlineStart = 0,
    Hblank = 1,
    Vblank = 2,
    /// Latches a pending NMI on the CPU.
    Nmi = 3,
    /// Latches a pending IRQ on the CPU.
    Irq = 4,
}

impl EventKind {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::ScanlineStart),
            1 => Some(Self::Hblank),
            2 => Some(Self::Vblank),
            3 => Some(Self::Nmi),
            4 => Some(Self::Irq),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
pub struct Scheduler {
    heap: BinaryHeap<Reverse<(u64, u64, EventKind)>>,
    next_seq: u64,
}

impl Scheduler {
    pub fn schedule(&mut self, at: u64, kind: EventKind) {
        self.heap.push(Reverse((at, self.next_seq, kind)));
        self.next_seq += 1;
    }

    /// The time of the earliest pending event, if any.
    pub fn next_due(&self) -> Option<u64> {
        self.heap.peek().map(|Reverse((at, _, _))| *at)
    }

    /// Removes and returns the earliest event if it is due at or before `now`.
    pub fn pop_due(&mut self, now: u64) -> Option<(u64, EventKind)> {
        if !self
            .heap
            .peek()
            .is_some_and(|Reverse((at, _, _))| *at <= now)
        {
            return None;
        }
        self.heap.pop().map(|Reverse((at, _, kind))| (at, kind))
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// True when at least one event of this kind is pending.
    pub fn contains(&self, kind: EventKind) -> bool {
        self.heap.iter().any(|Reverse((_, _, k))| *k == kind)
    }

    pub fn save(&self, out: &mut StateWriter) {
        // Sorting makes the bytes independent of the heap's internal layout.
        let mut items: Vec<(u64, u64, EventKind)> =
            self.heap.iter().map(|Reverse(item)| *item).collect();
        items.sort();
        out.put_u64(self.next_seq);
        out.put_u32(items.len() as u32);
        for (at, seq, kind) in items {
            out.put_u64(at);
            out.put_u64(seq);
            out.put_u8(kind as u8);
        }
    }

    pub fn load(&mut self, input: &mut StateReader) -> Result<(), StateError> {
        self.next_seq = input.get_u64()?;
        let count = input.get_u32()?;
        self.heap.clear();
        for _ in 0..count {
            let at = input.get_u64()?;
            let seq = input.get_u64()?;
            let kind = EventKind::from_u8(input.get_u8()?).ok_or(StateError::BadValue)?;
            self.heap.push(Reverse((at, seq, kind)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_pop_in_time_order() {
        let mut s = Scheduler::default();
        s.schedule(30, EventKind::Hblank);
        s.schedule(10, EventKind::ScanlineStart);
        s.schedule(20, EventKind::Vblank);
        assert_eq!(s.pop_due(100), Some((10, EventKind::ScanlineStart)));
        assert_eq!(s.pop_due(100), Some((20, EventKind::Vblank)));
        assert_eq!(s.pop_due(100), Some((30, EventKind::Hblank)));
        assert_eq!(s.pop_due(100), None);
    }

    #[test]
    fn same_time_events_keep_insertion_order() {
        let mut s = Scheduler::default();
        s.schedule(5, EventKind::Vblank);
        s.schedule(5, EventKind::Hblank);
        s.schedule(5, EventKind::ScanlineStart);
        assert_eq!(s.pop_due(5), Some((5, EventKind::Vblank)));
        assert_eq!(s.pop_due(5), Some((5, EventKind::Hblank)));
        assert_eq!(s.pop_due(5), Some((5, EventKind::ScanlineStart)));
    }

    #[test]
    fn future_events_stay_queued() {
        let mut s = Scheduler::default();
        s.schedule(50, EventKind::Hblank);
        assert_eq!(s.pop_due(49), None);
        assert_eq!(s.next_due(), Some(50));
        assert_eq!(s.pop_due(50), Some((50, EventKind::Hblank)));
        assert!(s.is_empty());
    }

    #[test]
    fn save_and_load_keep_tie_order() {
        let mut s = Scheduler::default();
        s.schedule(5, EventKind::Vblank);
        s.schedule(5, EventKind::Hblank);

        let mut w = StateWriter::new();
        s.save(&mut w);
        let mut loaded = Scheduler::default();
        loaded
            .load(&mut StateReader::new(w.into_bytes()))
            .expect("load should succeed");

        assert_eq!(loaded.pop_due(5), Some((5, EventKind::Vblank)));
        assert_eq!(loaded.pop_due(5), Some((5, EventKind::Hblank)));
    }
}
