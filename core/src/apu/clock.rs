//! Master-clock to SPC700 clock conversion, as an integer accumulator.
//!
//! ASSUMPTION (from memory, not yet checked against a source): the APU crystal
//! is 24.576 MHz, the SPC700 runs at that divided by 24 (1.024 MHz), and the
//! NTSC master clock is 945/44 MHz. That gives 5632 SPC cycles for every
//! 118125 master cycles.
//!
//! The accumulator carries the leftover fraction forward. Integer arithmetic
//! keeps the core deterministic, and the total depends only on the master
//! time, not on how the catch-up calls are split.

/// SPC cycles per ratio period. ASSUMPTION.
pub const SPC_NUMERATOR: u64 = 5632;
/// Master cycles per ratio period. ASSUMPTION.
pub const MASTER_DENOMINATOR: u64 = 118_125;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SpcClock {
    /// Master-clock time the SPC has been brought up to.
    synced_to: u64,
    /// Fraction of an SPC cycle carried forward, in units of 1/MASTER_DENOMINATOR.
    remainder: u64,
    /// Whole SPC cycles run so far.
    cycles: u64,
}

impl SpcClock {
    /// A clock that starts at master time `master` with no cycles run.
    pub fn starting_at(master: u64) -> Self {
        Self {
            synced_to: master,
            remainder: 0,
            cycles: 0,
        }
    }

    /// Rebuilds a clock from saved fields. None when the remainder is out of range.
    pub fn restore(synced_to: u64, remainder: u64, cycles: u64) -> Option<Self> {
        if remainder >= MASTER_DENOMINATOR {
            return None;
        }
        Some(Self {
            synced_to,
            remainder,
            cycles,
        })
    }

    /// Brings the SPC clock up to master time `master`. Earlier times do nothing.
    pub fn advance_to(&mut self, master: u64) {
        if master <= self.synced_to {
            return;
        }
        let gap = master - self.synced_to;
        self.synced_to = master;
        let total = self.remainder + gap * SPC_NUMERATOR;
        self.cycles += total / MASTER_DENOMINATOR;
        self.remainder = total % MASTER_DENOMINATOR;
    }

    pub fn synced_to(&self) -> u64 {
        self.synced_to
    }

    pub fn remainder(&self) -> u64 {
        self.remainder
    }

    pub fn cycles(&self) -> u64 {
        self.cycles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 262 lines of 1364 master clocks.
    const FRAME_MASTER: u64 = 262 * 1364;

    #[test]
    fn one_frame_is_17038_spc_cycles() {
        let mut c = SpcClock::default();
        c.advance_to(FRAME_MASTER);
        assert_eq!(c.cycles(), 17_038);
    }

    #[test]
    fn split_catch_up_matches_a_single_catch_up() {
        let mut whole = SpcClock::default();
        whole.advance_to(FRAME_MASTER);

        let mut split = SpcClock::default();
        for t in (1..=FRAME_MASTER).step_by(999) {
            split.advance_to(t);
        }
        split.advance_to(FRAME_MASTER);
        assert_eq!(split, whole);
    }

    #[test]
    fn earlier_times_do_nothing() {
        let mut c = SpcClock::default();
        c.advance_to(1000);
        let before = c;
        c.advance_to(500);
        assert_eq!(c, before);
    }

    #[test]
    fn restore_rejects_a_remainder_outside_the_ratio_period() {
        assert!(SpcClock::restore(0, MASTER_DENOMINATOR - 1, 0).is_some());
        assert!(SpcClock::restore(0, MASTER_DENOMINATOR, 0).is_none());
    }
}
