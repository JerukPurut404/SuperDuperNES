//! The volume envelope: Direct gain, GAIN modes, ADSR and Release.
//!
//! Source: Anomie's S-DSP doc, VxADSR1, VxADSR2, VxGAIN and COUNTERS. A voice
//! calls `Envelope::step` once per output sample. The level moves only when
//! the global counter fires the envelope's rate. Release fires every sample.
//!
//! The Attack, Decay and Sustain transitions run in every mode. The doc's
//! CRITICAL NOTE says "These updates happen even when ADSR mode is not
//! selected." So a stage reached in GAIN mode carries into ADSR mode if ADSR
//! is switched on later.
//!
//! ASSUMPTION: in GAIN mode the stage transitions use the same thresholds as
//! ADSR mode. The doc's note does not spell out the GAIN case.
//! ASSUMPTION: the Attack-to-Decay test also fires for negative values (the doc says
//! "negative values also trigger this").
//! ASSUMPTION: linear and exponential modes use the clamped level as their base.
//! Bent Increase uses the saved pre-clamp value (the doc's step 4).
use super::counter::GlobalCounter;

/// Largest envelope level (11 bits).
pub const LEVEL_MAX: i32 = 0x7FF;

/// Release subtracts this every sample.
const RELEASE_STEP: i32 = 8;

/// Attack with aaaa == 15 adds this every sample.
const FAST_ATTACK_STEP: i32 = 1024;

/// The envelope settings of one voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub adsr1: u8,
    pub adsr2: u8,
    pub gain: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub stage: Stage,
    /// The envelope value, 0..=0x7FF. ENVX shows `level >> 4`.
    pub level: i32,
    /// The value before clamping on the last update (the doc's step 4).
    pub last_raw: i32,
}

impl Default for Envelope {
    /// Power-on and reset: every voice is in Release at level 0.
    fn default() -> Self {
        Envelope {
            stage: Stage::Release,
            level: 0,
            last_raw: 0,
        }
    }
}

pub fn linear_decrease(e: i32) -> i32 {
    e - 32
}

pub fn exp_decrease(e: i32) -> i32 {
    e - (((e - 1) >> 8) + 1)
}

pub fn linear_increase(e: i32) -> i32 {
    e + 32
}

pub fn bent_increase(e: i32) -> i32 {
    if e < 0x600 {
        e + 32
    } else {
        e + 8
    }
}

impl Envelope {
    /// KON: level 0, Attack, from the start.
    pub fn key_on(&mut self) {
        self.stage = Stage::Attack;
        self.level = 0;
        self.last_raw = 0;
    }

    /// KOFF: Release. The level stays where it is and falls from there.
    pub fn key_off(&mut self) {
        self.stage = Stage::Release;
    }

    /// FLG bit 7: Release and level 0.
    pub fn soft_reset(&mut self) {
        self.stage = Stage::Release;
        self.level = 0;
        self.last_raw = 0;
    }

    fn commit(&mut self, raw: i32) {
        self.last_raw = raw;
        self.level = raw.clamp(0, LEVEL_MAX);
    }

    /// One output sample of envelope processing.
    pub fn step(&mut self, s: Settings, counter: &GlobalCounter) {
        if self.stage == Stage::Release {
            let raw = self.level - RELEASE_STEP;
            self.commit(raw);
            return;
        }

        let adsr_on = (s.adsr1 & 0x80) != 0;
        let updated = if adsr_on {
            self.adsr_update(s, counter)
        } else {
            self.gain_update(s, counter)
        };

        if let Some(raw) = updated {
            self.commit(raw);
            if self.stage == Stage::Attack && !(0..=LEVEL_MAX).contains(&raw) {
                self.stage = Stage::Decay;
            }
        }

        // Sustain level is the top three bits of the level, from ADSR2 bits 7-5.
        // Checked in every mode (see the module doc).
        if self.stage == Stage::Decay && (self.level >> 8) == i32::from(s.adsr2 >> 5) {
            self.stage = Stage::Sustain;
        }
    }

    /// The level update in ADSR mode, by stage. Returns the raw value, or None
    /// when the stage's rate does not fire this sample.
    fn adsr_update(&self, s: Settings, counter: &GlobalCounter) -> Option<i32> {
        match self.stage {
            Stage::Attack => {
                let a = s.adsr1 & 0x0F;
                if a == 15 {
                    // Fastest attack: R=31 and E += 1024, every sample.
                    Some(self.level + FAST_ATTACK_STEP)
                } else if counter.fires(2 * a + 1) {
                    Some(linear_increase(self.level))
                } else {
                    None
                }
            }
            Stage::Decay => {
                let d = (s.adsr1 >> 4) & 0x07;
                if counter.fires(16 + 2 * d) {
                    Some(exp_decrease(self.level))
                } else {
                    None
                }
            }
            Stage::Sustain => {
                if counter.fires(s.adsr2 & 0x1F) {
                    Some(exp_decrease(self.level))
                } else {
                    None
                }
            }
            // Release is handled by the early return in `step`.
            Stage::Release => None,
        }
    }

    /// The level update with ADSR off, from GAIN. Returns the raw value, or
    /// None when the GAIN rate does not fire this sample.
    fn gain_update(&self, s: Settings, counter: &GlobalCounter) -> Option<i32> {
        if (s.gain & 0x80) == 0 {
            // Direct gain: the level is GGGGGGG0000 and the rate does not matter.
            return Some(i32::from(s.gain & 0x7F) << 4);
        }
        if !counter.fires(s.gain & 0x1F) {
            return None;
        }
        Some(match (s.gain >> 5) & 0x03 {
            0 => linear_decrease(self.level),
            1 => exp_decrease(self.level),
            2 => linear_increase(self.level),
            _ => bent_increase(self.last_raw),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apu::dsp::counter::GlobalCounter;

    const IDLE: Settings = Settings {
        adsr1: 0,
        adsr2: 0,
        gain: 0,
    };

    fn run(env: &mut Envelope, s: Settings, counter: &mut GlobalCounter, samples: u32) {
        for _ in 0..samples {
            env.step(s, counter);
            counter.tick();
        }
    }

    #[test]
    fn exp_decrease_matches_the_doc_formula() {
        assert_eq!(exp_decrease(0x7FF), 0x7F7);
        assert_eq!(exp_decrease(256), 255);
        assert_eq!(exp_decrease(255), 254);
        assert_eq!(exp_decrease(0), 0);
    }

    #[test]
    fn linear_and_bent_increase_use_their_steps() {
        assert_eq!(linear_increase(0), 32);
        assert_eq!(linear_decrease(0), -32);
        assert_eq!(bent_increase(0x5FF), 0x61F);
        assert_eq!(bent_increase(0x600), 0x608);
    }

    #[test]
    fn direct_gain_is_seven_bits_shifted_by_four() {
        let mut env = Envelope::default();
        env.key_on();
        let counter = GlobalCounter::default();
        let direct = |gain| Settings {
            adsr1: 0,
            adsr2: 0,
            gain,
        };
        env.step(direct(0x7F), &counter);
        assert_eq!(env.level, 0x7F0);
        env.step(direct(0x40), &counter);
        assert_eq!(env.level, 0x400);
        env.step(direct(0x00), &counter);
        assert_eq!(env.level, 0);
    }

    #[test]
    fn key_on_starts_attack_from_zero() {
        let mut env = Envelope::default();
        env.key_on();
        assert_eq!(env.stage, Stage::Attack);
        assert_eq!(env.level, 0);
    }

    #[test]
    fn key_off_releases_and_soft_reset_zeroes() {
        let mut env = Envelope::default();
        env.key_on();
        env.level = 0x123;
        env.key_off();
        assert_eq!(env.stage, Stage::Release);
        assert_eq!(env.level, 0x123);
        env.soft_reset();
        assert_eq!(env.stage, Stage::Release);
        assert_eq!(env.level, 0);
    }

    #[test]
    fn release_drops_eight_per_sample_and_stops_at_zero() {
        let mut env = Envelope {
            stage: Stage::Release,
            level: LEVEL_MAX,
            last_raw: LEVEL_MAX,
        };
        let mut counter = GlobalCounter::default();
        env.step(IDLE, &counter);
        assert_eq!(env.level, 0x7F7);
        run(&mut env, IDLE, &mut counter, 300);
        assert_eq!(env.level, 0);
    }

    #[test]
    fn fastest_attack_reaches_decay_in_two_samples() {
        // aaaa = 15 adds 1024 per sample. 0 + 1024 stays in Attack. 1024 + 1024
        // = 2048 is above 0x7FF, so the stage becomes Decay and the level is clamped.
        let mut env = Envelope::default();
        env.key_on();
        let counter = GlobalCounter::default();
        let s = Settings {
            adsr1: 0x8F,
            adsr2: 0,
            gain: 0,
        };
        env.step(s, &counter);
        assert_eq!(env.stage, Stage::Attack);
        assert_eq!(env.level, 1024);
        env.step(s, &counter);
        assert_eq!(env.stage, Stage::Decay);
        assert_eq!(env.level, LEVEL_MAX);
    }

    #[test]
    fn gain_mode_runs_the_attack_to_decay_transition() {
        // ADSR off. GAIN = 1 10 11111: linear increase at R=31, every sample.
        // From 2016, one step gives 2048, which is above 0x7FF, so the stage
        // moves to Decay even though ADSR is off (the doc's CRITICAL NOTE).
        let mut env = Envelope {
            stage: Stage::Attack,
            level: 2016,
            last_raw: 2016,
        };
        let counter = GlobalCounter::default();
        let s = Settings {
            adsr1: 0,
            adsr2: 0,
            gain: 0xDF,
        };
        env.step(s, &counter);
        assert_eq!(env.level, LEVEL_MAX);
        assert_eq!(env.stage, Stage::Decay);
    }

    #[test]
    fn attack_rate_one_reaches_480_after_one_counter_cycle() {
        // aaaa = 0 gives R = 1 (period 2048) and +32 per event. One full
        // cycle has 15 events, so 15 * 32 = 480.
        let mut env = Envelope::default();
        env.key_on();
        let mut counter = GlobalCounter::default();
        let s = Settings {
            adsr1: 0x80,
            adsr2: 0,
            gain: 0,
        };
        run(&mut env, s, &mut counter, 30_720);
        assert_eq!(env.level, 480);
        assert_eq!(env.stage, Stage::Attack);
    }

    #[test]
    fn decay_reaches_sustain_level_three() {
        let mut env = Envelope {
            stage: Stage::Decay,
            level: LEVEL_MAX,
            last_raw: LEVEL_MAX,
        };
        let mut counter = GlobalCounter::default();
        // ADSR on, decay d=0 (R=16), sustain level 3 (ADSR2 bits 7-5 = 011).
        let s = Settings {
            adsr1: 0x80,
            adsr2: 0x60,
            gain: 0,
        };
        let mut steps = 0;
        while env.stage != Stage::Sustain && steps < 2 * 30_720 {
            env.step(s, &counter);
            counter.tick();
            steps += 1;
        }
        assert_eq!(env.stage, Stage::Sustain);
        assert_eq!(env.level >> 8, 3);
    }

    #[test]
    fn linear_decrease_clamps_at_zero() {
        // GAIN = 1 00 11111: linear decrease at R=31, every sample.
        let mut env = Envelope {
            stage: Stage::Attack,
            level: LEVEL_MAX,
            last_raw: LEVEL_MAX,
        };
        let mut counter = GlobalCounter::default();
        let s = Settings {
            adsr1: 0,
            adsr2: 0,
            gain: 0x9F,
        };
        run(&mut env, s, &mut counter, 63);
        assert_eq!(env.level, 31);
        env.step(s, &counter);
        assert_eq!(env.level, 0);
        assert_eq!(env.last_raw, -1);
    }

    #[test]
    fn gain_mode_only_moves_when_its_rate_fires() {
        // GAIN = 1 10 00001: linear increase at R=1 (period 2048, offset 0).
        let mut env = Envelope {
            stage: Stage::Attack,
            level: 0,
            last_raw: 0,
        };
        let mut counter = GlobalCounter::default();
        let s = Settings {
            adsr1: 0,
            adsr2: 0,
            gain: 0xC1,
        };
        env.step(s, &counter);
        assert_eq!(env.level, 32);
        counter.tick();
        env.step(s, &counter);
        assert_eq!(env.level, 32);
    }
}
