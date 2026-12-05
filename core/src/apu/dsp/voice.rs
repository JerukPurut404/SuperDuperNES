//! Sample generation for one S-DSP voice, before VxVOLL and VxVOLR.
//!
//! Source: Anomie's S-DSP doc, BRR decoding, interpolation, pitch, KON and
//! voice sample generation. BRR and interpolation use signed 15-bit values.
//! The result exported to the mixer and the next voice is left-aligned i16.
//!
//! ASSUMPTION: this layer takes one snapshot of its inputs per voice sample.
//! A two-byte BRR fetch is atomic here. SPC writes between S1-S9, the global
//! KON/KOFF poll, and the exact ENVX/OUTX/ENDX publication slots are not
//! modelled by this function.
//!
//! ASSUMPTION: on a coincident KON and KOFF strobe, restart the BRR reader
//! but leave the envelope in Release. A held soft reset also keeps it at 0.
//!
//! ASSUMPTION: on cold construction the ring, BRR cursor and pitch index are
//! zero. A later KON does not clear the ring.

use super::brr::{self, Header};
use super::counter::GlobalCounter;
use super::envelope::{Envelope, Settings};

const GROUP: usize = 4;
const RING: usize = 3 * GROUP;
const TURN: u16 = 0x4000;

/// Per-voice registers plus the previous voice's signed, left-aligned output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceInput {
    /// Hardware voice number, 0..=7.
    pub number: u8,
    pub srcn: u8,
    /// Only the low 14 bits are used.
    pub pitch: u16,
    pub envelope: Settings,
    /// Post-envelope, before the previous voice's left/right volumes.
    pub previous_output: i16,
}

/// Inputs supplied by the global DSP. KON and KOFF are sampled strobes:
/// supply zero on a sample where they were not polled. Default means no
/// asserted signals, not the power-on contents of the DSP registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub dir: u8,
    pub kon: u8,
    pub koff: u8,
    pub pmon: u8,
    pub non: u8,
    /// Low 15 bits of the global noise generator; bit 14 is the sign.
    pub noise_word: u16,
    pub soft_reset: bool,
}

/// A change to this voice's bit in the global ENDX register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndxChange {
    Keep,
    Set,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceSample {
    /// Signed, left-aligned, post-envelope mono sample. Bit 0 is zero.
    pub mono: i16,
    /// Upper seven bits of the envelope used for this sample.
    pub envx: u8,
    pub endx: EndxChange,
}

impl VoiceSample {
    /// Raw OUTX register byte, including the sign bit.
    pub fn outx(self) -> u8 {
        self.mono.to_be_bytes()[0]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voice {
    envelope: Envelope,
    ring: [i16; RING],
    /// Physical start of the oldest group: 0, 4 or 8.
    head: u8,
    /// 0..=0x7FFF. Bits 12..14 select the integer sample position.
    index: u16,
    /// Address of the current BRR header, in physical ARAM.
    block: u16,
    /// Next four-sample group in that block, 0..=3.
    group: u8,
    /// Silent samples remaining after KON, 5 down to 0.
    preroll: u8,
}

fn directory_entry(dir: u8, srcn: u8) -> u16 {
    (u16::from(dir) << 8).wrapping_add(4 * u16::from(srcn))
}

fn read_word(aram: &[u8], address: u16) -> u16 {
    u16::from_le_bytes([
        aram[usize::from(address)],
        aram[usize::from(address.wrapping_add(1))],
    ])
}

fn pitch_increment(pitch: u16, previous: i16, bit: u8, pmon: u8, non: u8) -> u16 {
    let base = i32::from(pitch & 0x3FFF);
    if (bit & pmon & !non & 0xFE) == 0 {
        return base as u16;
    }
    // Keep this signed. At previous == -32768 the adjustment is -base.
    let adjustment = ((i32::from(previous) >> 5) * base) >> 10;
    (base + adjustment) as u16
}

impl Voice {
    fn interpolate(&self, gauss: &[i16; 512]) -> i32 {
        let start = usize::from(self.head) + usize::from(self.index >> 12);
        let d = usize::from((self.index >> 4) & 0xFF);

        let tap = |offset: usize, coefficient: usize| {
            let sample = i32::from(self.ring[(start + offset) % RING]);
            (sample * i32::from(gauss[coefficient])) >> 11
        };

        // Shift each product separately. Wrap after tap three, not after
        // tap four; the final operation is saturation instead.
        let first_three = tap(0, 255 - d) + tap(1, 511 - d) + tap(2, 256 + d);
        (brr::clip15(first_three) + tap(3, d)).clamp(-0x4000, 0x3FFF)
    }

    fn decode_group(&mut self, aram: &[u8], dir: u8, srcn: u8) -> EndxChange {
        let header = Header::parse(aram[usize::from(self.block)]);
        let starting_end_block = self.group == 0 && header.end_flag;

        if starting_end_block && !header.loop_flag {
            // Same envelope operation as soft reset: Release immediately at
            // zero. This is not a command to stop the BRR reader.
            self.envelope.soft_reset();
        }

        let address = self.block.wrapping_add(1 + 2 * u16::from(self.group));
        let a = aram[usize::from(address)];
        let b = aram[usize::from(address.wrapping_add(1))];
        let nibbles = [a >> 4, a & 0x0F, b >> 4, b & 0x0F];

        let pos = usize::from(self.head);
        let mut y1 = i32::from(self.ring[(pos + RING - 1) % RING]);
        let mut y2 = i32::from(self.ring[(pos + RING - 2) % RING]);

        // Groups are aligned to four, so the destination slice is contiguous
        // even though the two history samples can be across the ring boundary.
        for (slot, nibble) in self.ring[pos..pos + GROUP].iter_mut().zip(nibbles) {
            let rd = brr::unfiltered(nibble, header.shift);
            let filtered = brr::apply_filter(header.filter, rd, y1, y2);
            let sample = brr::clip15(brr::clamp16(filtered));
            *slot = sample as i16;
            y2 = y1;
            y1 = sample;
        }

        self.head = ((pos + GROUP) % RING) as u8;
        self.group += 1;
        if self.group == 4 {
            self.group = 0;
            self.block = if header.end_flag {
                // Fetch the loop pointer from the current DIR/SRCN entry.
                // Do not cache a copy at KON.
                read_word(aram, directory_entry(dir, srcn).wrapping_add(2))
            } else {
                self.block.wrapping_add(brr::BLOCK_BYTES as u16)
            };
        }

        if starting_end_block {
            EndxChange::Set
        } else {
            EndxChange::Keep
        }
    }

    fn advance_source(
        &mut self,
        aram: &[u8],
        input: VoiceInput,
        signals: Signals,
        bit: u8,
    ) -> EndxChange {
        match self.preroll {
            5 => {
                // Sample #1 after KON: fetch start address, but no BRR data.
                self.block = read_word(aram, directory_entry(signals.dir, input.srcn));
                self.group = 0;
                EndxChange::Keep
            }
            // Samples #2, #3 and #4: prime all twelve physical slots.
            2..=4 => self.decode_group(aram, signals.dir, input.srcn),
            // Sample #5: the envelope can step, but the index does not.
            1 => EndxChange::Keep,
            0 => {
                // Interpolation has already used the incoming index. Service
                // a pending turn, then add pitch for the following sample.
                let event = if self.index >= TURN {
                    self.index -= TURN;
                    self.decode_group(aram, signals.dir, input.srcn)
                } else {
                    EndxChange::Keep
                };

                let increment = pitch_increment(
                    input.pitch,
                    input.previous_output,
                    bit,
                    signals.pmon,
                    signals.non,
                );
                self.index = (u32::from(self.index) + u32::from(increment)).min(0x7FFF) as u16;
                event
            }
            _ => unreachable!("private KON countdown is always 0..=5"),
        }
    }

    /// Produce one sample. `aram` is the 64 KiB physical RAM, not the SPC
    /// bus view with registers and the IPL overlay. The caller owns the
    /// Gaussian table and ticks the shared counter, not each voice.
    pub fn step(
        &mut self,
        input: VoiceInput,
        signals: Signals,
        aram: &[u8],
        gauss: &[i16; 512],
        counter: &GlobalCounter,
    ) -> VoiceSample {
        debug_assert_eq!(aram.len(), 0x1_0000);
        assert!(input.number < 8, "voice number must be 0..=7");
        let bit = 1u8 << input.number;
        let delay = self.preroll;
        let level = if delay == 0 { self.envelope.level } else { 0 };

        let mono = if level == 0 {
            0
        } else {
            let source = if signals.non & bit != 0 {
                brr::clip15(i32::from(signals.noise_word))
            } else {
                self.interpolate(gauss)
            };
            // Apply E to a signed 15-bit sample. Only then left-align it
            // for OUTX, pitch modulation and the later stereo mixer.
            (((source * level) >> 11) * 2) as i16
        };

        // The old voice still gets its last pending decode on sample #0.
        let mut endx = self.advance_source(aram, input, signals, bit);
        self.preroll = delay.saturating_sub(1);

        let kon = signals.kon & bit != 0;
        if kon {
            self.envelope.key_on();
            self.head = 0;
            self.index = 0;
            self.preroll = 5;
            endx = EndxChange::Clear;
        }

        if signals.soft_reset {
            self.envelope.soft_reset();
        } else {
            if signals.koff & bit != 0 {
                self.envelope.key_off();
            }
            if !kon && delay <= 1 {
                self.envelope.step(input.envelope, counter);
            }
        }

        VoiceSample {
            mono,
            envx: (level >> 4) as u8,
            endx,
        }
    }
}

impl Voice {
    /// Writes this voice's state. The order of these fields is the save format.
    pub fn save(&self, out: &mut crate::state::StateWriter) {
        out.put_u8(stage_code(self.envelope.stage));
        out.put_u16(self.envelope.level as u16);
        out.put_u16(self.envelope.last_raw as u16);
        for sample in self.ring {
            out.put_u16(sample as u16);
        }
        out.put_u8(self.head);
        out.put_u16(self.index);
        out.put_u16(self.block);
        out.put_u8(self.group);
        out.put_u8(self.preroll);
    }

    /// Reads a voice written by `save`. Values the core never produces are rejected.
    pub fn parse(input: &mut crate::state::StateReader) -> Result<Self, crate::state::StateError> {
        let stage = stage_from(input.get_u8()?).ok_or(crate::state::StateError::BadValue)?;
        let level = i32::from(input.get_u16()?);
        if level > 0x7FF {
            return Err(crate::state::StateError::BadValue);
        }
        let last_raw = i32::from(input.get_u16()? as i16);
        let mut ring = [0i16; RING];
        for slot in ring.iter_mut() {
            *slot = input.get_u16()? as i16;
        }
        let head = input.get_u8()?;
        if !matches!(head, 0 | 4 | 8) {
            return Err(crate::state::StateError::BadValue);
        }
        let index = input.get_u16()?;
        if index > 0x7FFF {
            return Err(crate::state::StateError::BadValue);
        }
        let block = input.get_u16()?;
        let group = input.get_u8()?;
        if group > 3 {
            return Err(crate::state::StateError::BadValue);
        }
        let preroll = input.get_u8()?;
        if preroll > 5 {
            return Err(crate::state::StateError::BadValue);
        }
        Ok(Self {
            envelope: Envelope {
                stage,
                level,
                last_raw,
            },
            ring,
            head,
            index,
            block,
            group,
            preroll,
        })
    }
}

fn stage_code(stage: super::envelope::Stage) -> u8 {
    use super::envelope::Stage;
    match stage {
        Stage::Attack => 0,
        Stage::Decay => 1,
        Stage::Sustain => 2,
        Stage::Release => 3,
    }
}

fn stage_from(code: u8) -> Option<super::envelope::Stage> {
    use super::envelope::Stage;
    match code {
        0 => Some(Stage::Attack),
        1 => Some(Stage::Decay),
        2 => Some(Stage::Sustain),
        3 => Some(Stage::Release),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apu::dsp::envelope::Stage;
    use crate::apu::dsp::tables::gaussian_construct_table;

    struct Rig {
        voice: Voice,
        input: VoiceInput,
        signals: Signals,
        counter: GlobalCounter,
        aram: Vec<u8>,
        gauss: [i16; 512],
    }

    impl Rig {
        fn new() -> Self {
            let mut aram = vec![0; 0x1_0000];
            // DIR=$20, SRCN=3: start=$4000, loop=$5000, little-endian.
            aram[0x200C..0x2010].copy_from_slice(&[0x00, 0x40, 0x00, 0x50]);
            Self {
                voice: Voice::default(),
                input: VoiceInput {
                    number: 0,
                    srcn: 3,
                    pitch: 0x1000,
                    envelope: Settings {
                        adsr1: 0,
                        adsr2: 0,
                        gain: 0x40,
                    },
                    previous_output: 0,
                },
                signals: Signals {
                    dir: 0x20,
                    ..Signals::default()
                },
                counter: GlobalCounter::default(),
                aram,
                gauss: gaussian_construct_table(),
            }
        }

        fn sample(&mut self) -> VoiceSample {
            let result = self.voice.step(
                self.input,
                self.signals,
                &self.aram,
                &self.gauss,
                &self.counter,
            );
            self.counter.tick();
            self.signals.kon = 0;
            self.signals.koff = 0;
            result
        }
    }

    #[test]
    fn constructed_gaussian_matches_three_published_taps() {
        let g = gaussian_construct_table();
        assert_eq!([g[0], g[128], g[511]], [0, 58, 1305]);
    }

    #[test]
    fn gaussian_uses_phase_order_and_shifts_each_product() {
        let mut v = Voice {
            head: 8,
            index: 0x2110,
            ..Voice::default()
        };
        // Integer index 2, phase 17. Physical slots are 10, 11, 0 and 1.
        v.ring[10] = 7;
        v.ring[11] = -3;
        v.ring[0] = 17;
        v.ring[1] = -1;

        let mut g = [0; 512];
        g[238] = 1024;
        g[494] = 512;
        g[273] = 256;
        g[17] = 128;
        // 3 - 1 + 2 - 1 = 3. Shifting only once after summing gives 4.
        assert_eq!(v.interpolate(&g), 3);
    }

    #[test]
    fn gaussian_wraps_the_first_three_taps_then_saturates_the_fourth() {
        let mut v = Voice::default();
        let mut g = [0; 512];
        for i in [255, 511, 256, 0] {
            g[i] = 1024;
        }

        v.ring[..4].copy_from_slice(&[16383, 16383, 16383, 0]);
        // 3 * 8191 wraps at signed 15 bits to -8195.
        assert_eq!(v.interpolate(&g), -8195);

        v.ring[..4].copy_from_slice(&[10000, 10000, 10000, 4096]);
        // 15000 + 2048 saturates; it must not wrap a second time.
        assert_eq!(v.interpolate(&g), 16383);
    }

    #[test]
    fn kon_primes_three_groups_and_first_sounds_on_sample_six() {
        let mut h = Rig::new();
        h.aram[0x4000] = 0xA0;
        h.aram[0x4001..0x4009].fill(0x44);
        // The real start address is not installed until after sample #0.
        h.aram[0x200C..0x200E].fill(0);
        h.signals.kon = 1;
        assert_eq!(h.sample().endx, EndxChange::Clear);

        h.aram[0x200C..0x200E].copy_from_slice(&0x4000u16.to_le_bytes());
        assert_eq!(h.sample().mono, 0); // #1
        assert_eq!((h.voice.block, h.voice.group), (0x4000, 0));
        assert_eq!(h.voice.ring, [0; RING]);

        for (group, head) in [(1, 4), (2, 8), (3, 0)] {
            assert_eq!(h.sample().mono, 0); // #2, #3, #4
            assert_eq!((h.voice.group, h.voice.head), (group, head));
            assert_eq!(h.voice.envelope.level, 0);
            assert_eq!(h.voice.index, 0);
        }
        assert_eq!(h.voice.ring, [2048; RING]);

        let five = h.sample();
        assert_eq!((five.mono, five.envx), (0, 0));
        assert_eq!(h.voice.envelope.level, 0x400);
        assert_eq!(h.voice.index, 0);

        let six = h.sample();
        assert!(six.mono > 0);
        assert_eq!(six.envx, 0x40);
        assert_eq!(h.voice.index, 0x1000);
    }

    #[test]
    fn retrigger_finishes_old_decode_and_preserves_physical_filter_history() {
        let mut h = Rig::new();
        h.voice.block = 0x3100;
        h.voice.head = 8;
        h.voice.index = TURN;
        h.aram[0x3100..0x3103].copy_from_slice(&[0x83, 0x11, 0x23]);
        h.aram[0x4000] = 0x04; // New block: filter 1, zero nibbles.

        h.signals.kon = 1;
        // KON clears the bit even though the old pending group had e=1.
        assert_eq!(h.sample().endx, EndxChange::Clear);
        assert_eq!(&h.voice.ring[8..], &[128, 128, 256, 384]);
        assert_eq!(h.voice.head, 0);

        h.sample(); // Start address.
        h.sample(); // First new group. y1 comes from physical slot 11.
        assert_eq!(h.voice.ring[0], 360); // 384 + ((-384) >> 4)
    }

    #[test]
    fn directory_arithmetic_and_brr_group_fetch_wrap_in_physical_aram() {
        let mut h = Rig::new();
        h.signals.dir = 0xFF;
        h.input.srcn = 0x41; // $FF00 + $0104 wraps to $0004.
        h.aram[4..6].copy_from_slice(&0xFFFEu16.to_le_bytes());
        h.aram[0xFFFE] = 0x10;
        h.aram[0xFFFF] = 0x27;
        h.aram[0] = 0x8F;

        h.signals.kon = 1;
        h.sample();
        h.sample();
        assert_eq!(h.voice.block, 0xFFFE);
        h.sample();
        assert_eq!(&h.voice.ring[..4], &[2, 7, -8, -1]);
    }

    #[test]
    fn unity_pitch_plays_the_sequence_across_ring_and_block_boundaries() {
        let mut h = Rig::new();
        // A synthetic half-weight first tap isolates sample order from the
        // table shape. Shift 3 gives 4*n; half-weight gives 2*n. Direct
        // gain $40 and left alignment then leave that even value unchanged.
        h.gauss.fill(0);
        h.gauss[255] = 1024;
        h.aram[0x4000..0x4009]
            .copy_from_slice(&[0x30, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0]);
        h.aram[0x4009..0x400C].copy_from_slice(&[0x30, 0x21, 0x03]);

        h.signals.kon = 1;
        h.sample();
        for _ in 0..5 {
            assert_eq!(h.sample().mono, 0);
        }
        for expected in [
            2, 4, 6, 8, 10, 12, 14, -16, -14, -12, -10, -8, -6, -4, -2, 0, 4, 2, 0, 6,
        ] {
            assert_eq!(h.sample().mono, expected);
        }
    }

    #[test]
    fn looping_end_sets_endx_once_and_refetches_the_current_loop_pointer() {
        let mut h = Rig::new();
        h.voice.block = 0x4000;
        h.voice.envelope.key_on();
        h.voice.envelope.level = 0x400;
        h.aram[0x4000] = 0x03; // End and loop.

        assert_eq!(h.voice.decode_group(&h.aram, 0x20, 3), EndxChange::Set);
        assert_eq!(h.voice.envelope.level, 0x400);
        assert_eq!(h.voice.envelope.stage, Stage::Attack);

        // Change both DIR and SRCN before the jump. The loop word of
        // DIR=$21, SRCN=1 is at $2106, not the old $200E.
        h.aram[0x2106..0x2108].copy_from_slice(&0x6789u16.to_le_bytes());
        for _ in 0..3 {
            assert_eq!(h.voice.decode_group(&h.aram, 0x21, 1), EndxChange::Keep);
        }
        assert_eq!((h.voice.block, h.voice.group), (0x6789, 0));
    }

    #[test]
    fn end_without_loop_silences_but_the_reader_still_takes_the_loop_address() {
        let mut h = Rig::new();
        h.voice.block = 0x4000;
        h.voice.index = TURN;
        h.voice.envelope.key_on();
        h.voice.envelope.level = 0x400;
        h.aram[0x4000] = 0x01;
        h.aram[0x5000..0x5003].copy_from_slice(&[0x10, 0x34, 0x56]);

        assert_eq!(h.sample().endx, EndxChange::Set);
        assert_eq!(h.voice.envelope.stage, Stage::Release);
        assert_eq!(h.voice.envelope.level, 0);
        for _ in 0..16 {
            let s = h.sample();
            assert_eq!((s.mono, s.endx), (0, EndxChange::Keep));
        }
        assert_eq!((h.voice.block, h.voice.group), (0x5000, 1));
        assert_eq!(&h.voice.ring[4..8], &[3, 4, 5, 6]);
    }

    #[test]
    fn pitch_masks_high_bits_and_modulates_neither_voice_zero_nor_noise() {
        // $D000 masked to 14 bits is $1000. Previous +$4000 adds 50%.
        assert_eq!(pitch_increment(0xD000, 0x4000, 2, 0xFF, 0), 0x1800);
        assert_eq!(pitch_increment(0xD000, 0x4000, 1, 0xFF, 0), 0x1000);
        assert_eq!(pitch_increment(0xD000, 0x4000, 2, 0xFF, 2), 0x1000);
        assert_eq!(pitch_increment(0x1000, i16::MIN, 2, 2, 0), 0);
    }

    #[test]
    fn pitch_index_saturates_and_the_pending_turn_fetches_one_group() {
        let mut h = Rig::new();
        h.input.number = 1;
        h.input.pitch = 0x3FFF;
        h.input.previous_output = 32766;
        h.signals.pmon = 2;
        h.voice.index = 0x3FFE;

        h.sample();
        assert_eq!(h.voice.index, 0x7FFF);
        assert_eq!(h.voice.group, 0);
        h.sample();
        assert_eq!(h.voice.index, 0x7FFF);
        assert_eq!((h.voice.head, h.voice.group), (4, 1));
    }

    #[test]
    fn noise_replaces_interpolation_before_envelope_and_outx() {
        let mut h = Rig::new();
        h.signals.non = 1;
        h.signals.noise_word = 0x4000; // -16384 as a signed 15-bit value.
        h.voice.envelope.key_on();
        h.voice.envelope.level = 0x400;
        h.input.envelope.gain = 0; // Applied after forming this output.

        let s = h.sample();
        assert_eq!((s.mono, s.envx, s.outx()), (-16384, 0x40, 0xC0));
        assert_eq!(h.voice.envelope.level, 0);
        assert_eq!(h.voice.index, 0x1000);
    }

    #[test]
    fn koff_and_soft_reset_do_not_freeze_brr_decoding() {
        let mut h = Rig::new();
        h.voice.envelope.key_on();
        h.voice.envelope.level = 0x28;
        h.voice.index = TURN;
        h.signals.koff = 1;

        h.sample();
        assert_eq!(h.voice.envelope.stage, Stage::Release);
        assert_eq!(h.voice.envelope.level, 0x20);
        assert_eq!(h.voice.group, 1);

        h.signals.soft_reset = true;
        for _ in 0..4 {
            h.sample();
        }
        assert_eq!(h.voice.envelope.level, 0);
        assert_eq!(h.voice.group, 2);
    }
}
