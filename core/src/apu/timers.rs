//! The three SPC700 timers. $FA-$FC write each timer's divider; $FD-$FF read
//! each timer's output.
//!
//! A timer has a stage counter and a 4-bit output counter. Each period the
//! stage counter goes up by one. When it reaches the divider, the stage
//! counter resets and the output counter goes up by one. A read clears the
//! output.
//!
//! ASSUMPTION: the periods come from the 8 kHz and 64 kHz timer rates at the
//! 1.024 MHz SPC clock: T0 and T1 tick every 128 SPC cycles, T2 every 16. The
//! phase is counted from SPC cycle 0. Not checked against a source yet.

use crate::state::{StateError, StateReader, StateWriter};

/// SPC cycles per tick for T0, T1 and T2.
pub const PERIODS: [u64; 3] = [128, 128, 16];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timer {
    enabled: bool,
    /// The raw value written to $FA-$FC. Zero means divide by 256.
    divider: u8,
    /// Ticks counted since the last output increment, from 0 to the divider minus one.
    stage: u16,
    /// The 4-bit output counter, read at $FD-$FF.
    counter: u8,
}

impl Timer {
    /// Turning a timer on starts a fresh stage count. Turning it off also
    /// clears the output.
    pub fn enable(&mut self, on: bool) {
        if self.enabled == on {
            return;
        }
        self.enabled = on;
        self.stage = 0;
        if !on {
            self.counter = 0;
        }
    }

    /// One tick. Does nothing while the timer is off.
    pub fn tick(&mut self) {
        if !self.enabled {
            return;
        }
        self.stage += 1;
        if self.stage >= self.period() {
            self.stage = 0;
            self.counter = (self.counter + 1) & 0x0F;
        }
    }

    /// Ticks per output increment. A divider of zero means 256.
    fn period(&self) -> u16 {
        if self.divider == 0 {
            256
        } else {
            u16::from(self.divider)
        }
    }

    pub fn divider(&self) -> u8 {
        self.divider
    }

    pub fn set_divider(&mut self, value: u8) {
        self.divider = value;
    }

    /// The output, without clearing it. Used by side-effect-free peeks.
    pub fn output(&self) -> u8 {
        self.counter
    }

    /// The output, cleared. Used by an SPC read.
    pub fn take_output(&mut self) -> u8 {
        std::mem::take(&mut self.counter)
    }

    pub fn save(&self, out: &mut StateWriter) {
        out.put_bool(self.enabled);
        out.put_u8(self.divider);
        out.put_u16(self.stage);
        out.put_u8(self.counter);
    }

    pub fn parse(input: &mut StateReader) -> Result<Self, StateError> {
        let enabled = input.get_bool()?;
        let divider = input.get_u8()?;
        let stage = input.get_u16()?;
        let counter = input.get_u8()?;
        if stage > 0xFF || counter > 0x0F {
            return Err(StateError::BadValue);
        }
        Ok(Self {
            enabled,
            divider,
            stage,
            counter,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divider_zero_means_256_ticks() {
        let mut timer = Timer::default();
        timer.enable(true);
        for _ in 0..255 {
            timer.tick();
        }
        assert_eq!(timer.output(), 0);
        timer.tick();
        assert_eq!(timer.output(), 1);
    }

    #[test]
    fn output_wraps_after_fifteen() {
        let mut timer = Timer::default();
        timer.set_divider(1);
        timer.enable(true);
        for _ in 0..15 {
            timer.tick();
        }
        assert_eq!(timer.output(), 15);
        timer.tick();
        assert_eq!(timer.output(), 0);
    }
}
