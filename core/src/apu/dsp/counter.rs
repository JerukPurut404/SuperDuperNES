//! The S-DSP global counter, in the modulus form of Anomie's S-DSP doc (COUNTERS).
//!
//! The counter runs from 0x77FF down to 0 and wraps. It starts at 0 on reset.
//! Rate R fires when (counter + offset[R]) % period[R] == 0, where
//! period[R] = 30720 / ENVELOPE_RATE_TABLE[R].
//!
//! ASSUMPTION: the counter ticks once per output sample, after the voices run.

use super::tables::ENVELOPE_RATE_TABLE;

/// Counter values in one full cycle: 0x7800 = 30720 samples.
pub const CYCLE: u32 = 0x7800;
/// The counter's highest value.
const TOP: u32 = CYCLE - 1;

/// Per-rate offsets from the doc's counter_offsets table, indexed by R.
/// Rate 0 is unused (infinite period). Rates 30 and 31 are 0, as in the doc.
pub const COUNTER_OFFSETS: [u32; 32] = [
    0, 0, 1040, 536, 0, 1040, 536, 0, // 0-7
    1040, 536, 0, 1040, 536, 0, 1040, 536, // 8-15
    0, 1040, 536, 0, 1040, 536, 0, 1040, // 16-23
    536, 0, 1040, 536, 0, 1040, 0, 0, // 24-31
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlobalCounter {
    value: u32,
}

impl GlobalCounter {
    pub fn value(&self) -> u32 {
        self.value
    }

    pub fn tick(&mut self) {
        self.value = if self.value == 0 { TOP } else { self.value - 1 };
    }

    /// True when rate `rate` (0-31) has an event on this sample.
    pub fn fires(&self, rate: u8) -> bool {
        let r = usize::from(rate & 0x1F);
        let entry = u32::from(ENVELOPE_RATE_TABLE[r]);
        if entry == 0 {
            return false;
        }
        let period = CYCLE / entry;
        (self.value + COUNTER_OFFSETS[r]).is_multiple_of(period)
    }
}

impl GlobalCounter {
    /// Writes the counter position. The rate table is constant and is not saved.
    pub fn save(&self, out: &mut crate::state::StateWriter) {
        out.put_u16(self.value as u16);
    }

    /// Reads a counter written by `save`.
    pub fn parse(input: &mut crate::state::StateReader) -> Result<Self, crate::state::StateError> {
        let value = u32::from(input.get_u16()?);
        if value > TOP {
            return Err(crate::state::StateError::BadValue);
        }
        Ok(Self { value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_starts_at_zero_and_wraps_from_zero_to_top() {
        let mut c = GlobalCounter::default();
        assert_eq!(c.value(), 0);
        c.tick();
        assert_eq!(c.value(), 0x77FF);
        c.tick();
        assert_eq!(c.value(), 0x77FE);
    }

    #[test]
    fn periods_match_the_doc_counter_rates() {
        // counter_rates[1..=31] from Anomie's S-DSP doc.
        let doc: [u32; 31] = [
            2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48,
            40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
        ];
        for (i, expected) in doc.iter().enumerate() {
            let rate = i + 1;
            let entry = u32::from(ENVELOPE_RATE_TABLE[rate]);
            assert_eq!(CYCLE / entry, *expected, "rate {rate}");
        }
    }

    #[test]
    fn rate_zero_never_fires() {
        let c = GlobalCounter::default();
        assert!(!c.fires(0));
    }

    #[test]
    fn rate_thirty_one_fires_every_sample() {
        let mut c = GlobalCounter::default();
        for _ in 0..100 {
            assert!(c.fires(31));
            c.tick();
        }
    }

    #[test]
    fn offset_rates_fire_at_their_doc_alignment() {
        // R=3: period 1280, offset 536. Counter value 744 gives 744 + 536 = 1280.
        let mut c = GlobalCounter::default();
        for _ in 0..(30_720 - 744) {
            c.tick();
        }
        assert_eq!(c.value(), 744);
        assert!(c.fires(3));
        c.tick();
        assert!(!c.fires(3));
    }
}
