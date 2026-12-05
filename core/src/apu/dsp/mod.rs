//! The S-DSP: the register file behind $F2/$F3, eight voices, the global
//! counter and noise, the echo unit, and the latest stereo output.
//!
//! The DSP makes one output sample every 32 SPC700 cycles. `Apu` calls
//! `run_sample` once per boundary. A sample reads the register file, runs the
//! voices in order, updates noise, publishes ENVX, OUTX and ENDX, ticks the
//! counter, runs the echo unit, and mixes the main output.
//!
//! Modules: `tables` holds the envelope rates and the Gaussian table; `brr`
//! decodes BRR blocks; `counter` is the global rate counter; `envelope` is the
//! volume envelope; `voice` fetches BRR groups and produces post-envelope mono
//! samples.
//!
//! ASSUMPTION: KON and KOFF are polled on every other output sample (the
//! even ones, counted from power-on). The reference's other poll phase is not
//! modelled. Writes stay pending between polls.
//! ASSUMPTION: the noise register updates before the voices in each sample.
//! ASSUMPTION: the DSP samples the register file once per output sample, so
//! SPC writes made during the sample are seen on the next one.
//! ASSUMPTION: the echo ring index advances after the echo write, and the ring
//! length is latched while the index is 0. The register-access cycles of ESA,
//! EDL, EFB, EVOL and FLG bit 5 are not modelled.
//! ASSUMPTION: EFB and EVOL compute `(sample * vol) >> 7` and cast to 16 bits
//! after the shift. The doc writes the EFB cast before the shift.
//! ASSUMPTION: the echo mix uses each voice's post-VxVOL sample, as the main
//! mix does.

pub mod brr;
pub mod counter;
pub mod envelope;
pub mod output;
pub mod tables;
pub mod voice;

use counter::GlobalCounter;
use envelope::Settings;
use output::AudioQueue;
use tables::GAUSS;
use voice::{EndxChange, Signals, Voice, VoiceInput};

use crate::state::{StateError, StateReader, StateWriter};

/// Register file size. Addresses $80-$FF mirror $00-$7F.
const REGS: usize = 128;
const VOICES: usize = 8;
const NOISE_SEED: u16 = 0x4000;
/// KON and KOFF are polled on samples whose index is a multiple of this.
const KON_POLL_INTERVAL: u64 = 2;
/// Longest echo ring: 15 blocks of 512 four-byte entries.
const ECHO_MAX_ENTRIES: u16 = 15 << 9;

const EFB: usize = 0x0D;
const MVOLL: usize = 0x0C;
const MVOLR: usize = 0x1C;
const EVOLL: usize = 0x2C;
const EVOLR: usize = 0x3C;
const PMON: usize = 0x2D;
const NON: usize = 0x3D;
const KON: usize = 0x4C;
const EON: usize = 0x4D;
const KOFF: usize = 0x5C;
const DIR: usize = 0x5D;
const ESA: usize = 0x6D;
const FLG: usize = 0x6C;
const ENDX: usize = 0x7C;
const EDL: usize = 0x7D;

/// FLG at power-on: soft reset, mute, and echo writes disabled.
const FLG_POWER_ON: u8 = 0xE0;
/// FLG bit 5 (the doc's "e"): echo ring writes disabled. Reads continue.
const FLG_ECHO_WRITE_OFF: u8 = 0x20;

#[derive(Clone, Debug)]
pub struct Dsp {
    regs: [u8; REGS],
    voices: [Voice; VOICES],
    counter: GlobalCounter,
    noise: u16,
    kon_pending: u8,
    koff_pending: u8,
    samples: u64,
    last: [i16; 2],
    /// Position in the echo ring, in four-byte entries.
    echo_index: u16,
    /// Ring length in entries, latched while `echo_index` is 0.
    echo_entries: u16,
    /// Last eight echo reads per channel. Index 7 is the newest, S(x-0).
    echo_history: [[i16; 8]; 2],
    /// Stereo output not yet drained by the frontend. I/O, not saved.
    audio: AudioQueue,
}

/// Equality covers emulation state only. The audio queue is I/O and is not
/// saved, so a restored `Dsp` starts with an empty queue and must still compare
/// equal to the original. Any new field of `Dsp` must be added here.
impl PartialEq for Dsp {
    fn eq(&self, other: &Self) -> bool {
        self.regs == other.regs
            && self.voices == other.voices
            && self.counter == other.counter
            && self.noise == other.noise
            && self.kon_pending == other.kon_pending
            && self.koff_pending == other.koff_pending
            && self.samples == other.samples
            && self.last == other.last
            && self.echo_index == other.echo_index
            && self.echo_entries == other.echo_entries
            && self.echo_history == other.echo_history
    }
}

impl Eq for Dsp {}

impl Default for Dsp {
    /// Power-on state. ASSUMPTION: registers other than FLG power on as zero.
    fn default() -> Self {
        let mut regs = [0u8; REGS];
        regs[FLG] = FLG_POWER_ON;
        Self {
            regs,
            voices: [Voice::default(); VOICES],
            counter: GlobalCounter::default(),
            noise: NOISE_SEED,
            kon_pending: 0,
            koff_pending: 0,
            samples: 0,
            last: [0; 2],
            echo_index: 0,
            echo_entries: 1,
            echo_history: [[0; 8]; 2],
            audio: AudioQueue::new(),
        }
    }
}

impl Dsp {
    /// Reads register `addr`. Addresses $80-$FF read the mirror at $00-$7F.
    pub fn read(&self, addr: u8) -> u8 {
        self.regs[usize::from(addr & 0x7F)]
    }

    /// Writes register `addr`, following the register rules.
    pub fn write(&mut self, addr: u8, value: u8) {
        // $80-$FF are read-only mirrors. ENVX and OUTX (low nibble 8 or 9) are
        // published by the voices, so the CPU cannot write them.
        if (addr & 0x80) != 0 || matches!(addr & 0x0F, 0x08 | 0x09) {
            return;
        }
        match usize::from(addr) {
            // Any write to ENDX clears every bit.
            ENDX => self.regs[ENDX] = 0,
            KON => {
                self.kon_pending |= value;
                self.regs[KON] = value;
            }
            KOFF => {
                self.koff_pending |= value;
                self.regs[KOFF] = value;
            }
            index => self.regs[index] = value,
        }
    }

    /// Output samples produced so far.
    pub fn samples_run(&self) -> u64 {
        self.samples
    }

    /// Drains the stereo output queued so far, as planar little-endian i16:
    /// all left samples, then all right samples.
    pub fn take_audio(&mut self) -> Vec<u8> {
        self.audio.take_planar()
    }

    /// Frames lost because the frontend did not drain the queue in time.
    pub fn audio_dropped(&self) -> u64 {
        self.audio.dropped()
    }

    /// One output sample: noise, every voice in order, publication, the
    /// global counter, the echo unit, then the main mix.
    pub fn run_sample(&mut self, aram: &mut [u8]) {
        let flg = self.regs[FLG];
        if self.counter.fires(flg & 0x1F) {
            self.noise = noise_step(self.noise);
        }
        // KON and KOFF writes stay pending until the next poll sample.
        let poll = self.samples.is_multiple_of(KON_POLL_INTERVAL);
        let (kon, koff) = if poll {
            (
                std::mem::take(&mut self.kon_pending),
                std::mem::take(&mut self.koff_pending),
            )
        } else {
            (0, 0)
        };
        let signals = Signals {
            dir: self.regs[DIR],
            kon,
            koff,
            pmon: self.regs[PMON],
            non: self.regs[NON],
            noise_word: self.noise,
            soft_reset: (flg & 0x80) != 0,
        };
        let eon = self.regs[EON];
        let mut left = 0i32;
        let mut right = 0i32;
        let mut echo_left = 0i32;
        let mut echo_right = 0i32;
        let mut previous = 0i16;
        for (number, voice) in self.voices.iter_mut().enumerate() {
            let base = number * 16;
            let input = VoiceInput {
                number: number as u8,
                srcn: self.regs[base + 4],
                pitch: u16::from(self.regs[base + 2]) | (u16::from(self.regs[base + 3]) << 8),
                envelope: Settings {
                    adsr1: self.regs[base + 5],
                    adsr2: self.regs[base + 6],
                    gain: self.regs[base + 7],
                },
                previous_output: previous,
            };
            let sample = voice.step(input, signals, aram, &GAUSS, &self.counter);
            self.regs[base + 8] = sample.envx;
            self.regs[base + 9] = sample.outx();
            let bit = 1u8 << number;
            match sample.endx {
                EndxChange::Keep => {}
                EndxChange::Set => self.regs[ENDX] |= bit,
                EndxChange::Clear => self.regs[ENDX] &= !bit,
            }
            let volume_left = i32::from(self.regs[base] as i8);
            let volume_right = i32::from(self.regs[base + 1] as i8);
            let mono = i32::from(sample.mono);
            left = mix_voice(left, mono, volume_left);
            right = mix_voice(right, mono, volume_right);
            if (eon & bit) != 0 {
                echo_left = mix_voice(echo_left, mono, volume_left);
                echo_right = mix_voice(echo_right, mono, volume_right);
            }
            previous = sample.mono;
        }
        self.counter.tick();

        // Echo: read and filter the current entry, mix the feedback, write the
        // result (unless FLG bit 5 is set), then move the ring index on.
        let fir_out = self.echo_fir(aram);
        let efb = i32::from(self.regs[EFB] as i8);
        let echo_out = [
            brr::clamp16(echo_left + echo_volume(fir_out[0], efb)),
            brr::clamp16(echo_right + echo_volume(fir_out[1], efb)),
        ];
        if (flg & FLG_ECHO_WRITE_OFF) == 0 {
            self.echo_write(aram, echo_out);
        }
        self.advance_echo_index();

        // Main: voices with MVOL, plus the filtered echo with EVOL, clamped.
        let mvoll = i32::from(self.regs[MVOLL] as i8);
        let mvolr = i32::from(self.regs[MVOLR] as i8);
        let evol_left = echo_volume(fir_out[0], i32::from(self.regs[EVOLL] as i8));
        let evol_right = echo_volume(fir_out[1], i32::from(self.regs[EVOLR] as i8));
        let main_left = brr::clamp16(brr::clamp16((left * mvoll) >> 7) + evol_left);
        let main_right = brr::clamp16(brr::clamp16((right * mvolr) >> 7) + evol_right);
        self.last = if (flg & 0x40) != 0 {
            [0, 0]
        } else {
            [main_left as i16, main_right as i16]
        };
        self.audio.push(self.last);
        self.samples += 1;
    }

    /// Start address of the current echo entry: ESA's high byte, then four
    /// bytes per entry. Wraps within 16 bits.
    fn echo_slot(&self) -> u16 {
        let base = u32::from(self.regs[ESA]) << 8;
        let offset = u32::from(self.echo_index) * 4;
        ((base + offset) & 0xFFFF) as u16
    }

    /// Reads the current entry for both channels, pushes each into its
    /// history, and returns the FIR output per channel.
    fn echo_fir(&mut self, aram: &[u8]) -> [i32; 2] {
        let slot = self.echo_slot();
        let coeffs: [i8; 8] = std::array::from_fn(|k| self.regs[k * 16 + 0x0F] as i8);
        let mut out = [0i32; 2];
        for (channel, history) in self.echo_history.iter_mut().enumerate() {
            let addr = slot.wrapping_add(2 * channel as u16);
            push_history(history, ram_word(aram, addr) >> 1);
            out[channel] = fir(history, &coeffs);
        }
        out
    }

    /// Writes both channels of the current entry, 15-bit left-aligned: bit 0
    /// of each word is zero.
    fn echo_write(&self, aram: &mut [u8], out: [i32; 2]) {
        let slot = self.echo_slot();
        for (channel, value) in out.iter().enumerate() {
            let addr = slot.wrapping_add(2 * channel as u16);
            set_ram_word(aram, addr, (*value & !1) as i16);
        }
    }

    /// Moves the ring index on. The length is latched only while the index is
    /// 0, so an EDL change takes effect at the start of the next lap.
    fn advance_echo_index(&mut self) {
        if self.echo_index == 0 {
            self.echo_entries = ring_entries(self.regs[EDL]);
        }
        self.echo_index += 1;
        if self.echo_index >= self.echo_entries {
            self.echo_index = 0;
        }
    }

    pub fn save(&self, out: &mut StateWriter) {
        out.put_bytes(&self.regs);
        for voice in &self.voices {
            voice.save(out);
        }
        self.counter.save(out);
        out.put_u16(self.noise);
        out.put_u8(self.kon_pending);
        out.put_u8(self.koff_pending);
        out.put_u64(self.samples);
        out.put_u16(self.last[0] as u16);
        out.put_u16(self.last[1] as u16);
        out.put_u16(self.echo_index);
        out.put_u16(self.echo_entries);
        for channel in &self.echo_history {
            for &sample in channel {
                out.put_u16(sample as u16);
            }
        }
    }

    pub fn parse(input: &mut StateReader) -> Result<Self, StateError> {
        let mut regs = [0u8; REGS];
        regs.copy_from_slice(&input.get_bytes(REGS)?);
        let mut voices = [Voice::default(); VOICES];
        for voice in voices.iter_mut() {
            *voice = Voice::parse(input)?;
        }
        let counter = GlobalCounter::parse(input)?;
        let noise = input.get_u16()?;
        if noise > 0x7FFF {
            return Err(StateError::BadValue);
        }
        let kon_pending = input.get_u8()?;
        let koff_pending = input.get_u8()?;
        let samples = input.get_u64()?;
        let last = [input.get_u16()? as i16, input.get_u16()? as i16];
        let echo_index = input.get_u16()?;
        let echo_entries = input.get_u16()?;
        if echo_entries == 0 || echo_entries > ECHO_MAX_ENTRIES || echo_index >= echo_entries {
            return Err(StateError::BadValue);
        }
        let mut echo_history = [[0i16; 8]; 2];
        for channel in echo_history.iter_mut() {
            for sample in channel.iter_mut() {
                *sample = input.get_u16()? as i16;
            }
        }
        Ok(Self {
            regs,
            voices,
            counter,
            noise,
            kon_pending,
            koff_pending,
            samples,
            last,
            echo_index,
            echo_entries,
            echo_history,
            audio: AudioQueue::new(),
        })
    }
}

/// One step of the 15-bit noise register. The feedback is bit 0 XOR bit 1,
/// inserted at bit 14.
fn noise_step(n: u16) -> u16 {
    let n = u32::from(n);
    let feedback = ((n << 14) ^ (n << 13)) & 0x4000;
    ((n >> 1) | feedback) as u16
}

/// Adds one voice to a stereo bus: `(sample * volume) >> 7`, then clamps the
/// bus to 16 bits. The shift and the clamp follow Anomie's S-DSP doc.
/// ASSUMPTION: `>>` on a negative product rounds toward negative infinity.
fn mix_voice(bus: i32, mono: i32, volume: i32) -> i32 {
    brr::clamp16(bus + ((mono * volume) >> 7))
}

/// `(sample * vol) >> 7`, cast to 16 bits. Used for EVOL and EFB.
fn echo_volume(sample: i32, vol: i32) -> i32 {
    i32::from(((sample * vol) >> 7) as i16)
}

/// Ring length in four-byte entries: EDL's low nibble times 512, where 0
/// means one entry (the doc's 4-byte minimum).
fn ring_entries(edl: u8) -> u16 {
    match edl & 0x0F {
        0 => 1,
        blocks => u16::from(blocks) << 9,
    }
}

/// Shifts the history left and stores the newest sample at index 7.
fn push_history(history: &mut [i16; 8], sample: i16) {
    history.rotate_left(1);
    history[7] = sample;
}

/// The 8-tap echo FIR for one channel (Anomie's S-DSP doc). `history[7]` is
/// S(x-0). The seven older taps are summed and wrapped to 16 bits, then the
/// newest tap is added with a clamp. The result drops bit 0.
fn fir(history: &[i16; 8], coeffs: &[i8; 8]) -> i32 {
    let older: i32 = history
        .iter()
        .zip(coeffs.iter())
        .take(7)
        .map(|(&s, &c)| (i32::from(s) * i32::from(c)) >> 6)
        .sum();
    let older = i32::from(older as i16);
    let newest = (i32::from(history[7]) * i32::from(coeffs[7])) >> 6;
    brr::clamp16(older + newest) & !1
}

/// Reads a little-endian 16-bit word from ARAM. The high byte wraps at $FFFF.
fn ram_word(aram: &[u8], addr: u16) -> i16 {
    let lo = aram[usize::from(addr)];
    let hi = aram[usize::from(addr.wrapping_add(1))];
    i16::from_le_bytes([lo, hi])
}

fn set_ram_word(aram: &mut [u8], addr: u16, value: i16) {
    let [lo, hi] = value.to_le_bytes();
    aram[usize::from(addr)] = lo;
    aram[usize::from(addr.wrapping_add(1))] = hi;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{StateReader, StateWriter};

    /// 64 KiB of silence.
    fn silent_ram() -> Vec<u8> {
        vec![0; 0x1_0000]
    }

    /// Directory at $2000 (DIR = $20): SRCN 0 starts and loops at $4000.
    /// The block at $4000 has shift 11, filter 0, loop and end flags, and
    /// nibbles of +7, so every decoded sample is 7168.
    fn sample_ram() -> Vec<u8> {
        let mut aram = silent_ram();
        aram[0x2000..0x2004].copy_from_slice(&[0x00, 0x40, 0x00, 0x40]);
        aram[0x4000] = 0xB3;
        aram[0x4001..0x4009].fill(0x77);
        aram
    }

    /// Keys voice 0 on: out of reset, unmuted, full volume, pitch $1000,
    /// ADSR off, direct gain $7F (level $7F0).
    fn key_voice_zero(d: &mut Dsp) {
        d.write(0x6C, 0x00);
        d.write(0x5D, 0x20);
        d.write(0x0C, 0x7F);
        d.write(0x1C, 0x7F);
        d.write(0x00, 0x7F);
        d.write(0x01, 0x7F);
        d.write(0x02, 0x00);
        d.write(0x03, 0x10);
        d.write(0x04, 0x00);
        d.write(0x05, 0x00);
        d.write(0x07, 0x7F);
        d.write(0x4C, 0x01);
    }

    fn run(d: &mut Dsp, aram: &mut [u8], samples: u32) {
        for _ in 0..samples {
            d.run_sample(aram);
        }
    }

    /// Keys voice 0 with the echo ring at $8000 (ESA $80, EDL 0, EFB 0),
    /// runs eight samples, and returns the left echo word at $8000.
    fn echo_word_after(eon: u8, flg: u8) -> i16 {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut d);
        d.write(0x4D, eon);
        d.write(0x6D, 0x80);
        d.write(0x7D, 0x00);
        d.write(0x6C, flg);
        run(&mut d, &mut aram, 8);
        ram_word(&aram, 0x8000)
    }

    #[test]
    fn power_on_is_muted_and_held_in_soft_reset() {
        let mut d = Dsp::default();
        let mut aram = silent_ram();
        assert_eq!(d.read(0x6C), 0xE0);
        run(&mut d, &mut aram, 3);
        assert_eq!(d.last, [0, 0]);
        assert_eq!(d.samples_run(), 3);
    }

    #[test]
    fn noise_is_a_fifteen_bit_lfsr_clocked_only_when_its_rate_fires() {
        let mut d = Dsp::default();
        let mut aram = silent_ram();
        d.write(0x6C, 0x00); // rate 0 never fires
        run(&mut d, &mut aram, 3);
        assert_eq!(d.noise, 0x4000);
        d.write(0x6C, 0x1F); // rate 31 fires every sample
        run(&mut d, &mut aram, 1);
        assert_eq!(d.noise, 0x2000);
        run(&mut d, &mut aram, 1);
        assert_eq!(d.noise, 0x1000);
    }

    #[test]
    fn envx_and_outx_cannot_be_written_and_the_mirrors_read_the_same_register() {
        let mut d = Dsp::default();
        d.write(0x08, 0x55);
        d.write(0x19, 0x55);
        assert_eq!((d.read(0x08), d.read(0x19)), (0, 0));
        d.regs[0x08] = 0x2A; // as a voice would publish it
        assert_eq!(d.read(0x88), 0x2A);
        d.write(0x88, 0x11);
        assert_eq!(d.read(0x08), 0x2A);
    }

    #[test]
    fn any_write_to_endx_clears_every_bit() {
        let mut d = Dsp::default();
        d.regs[ENDX] = 0xFF;
        d.write(0x7C, 0x01);
        assert_eq!(d.read(0x7C), 0);
    }

    #[test]
    fn kon_and_koff_latch_until_a_sample_consumes_them() {
        let mut d = Dsp::default();
        let mut aram = silent_ram();
        d.write(0x4C, 0x01);
        d.write(0x5C, 0x02);
        assert_eq!((d.kon_pending, d.koff_pending), (0x01, 0x02));
        assert_eq!(d.read(0x4C), 0x01);
        run(&mut d, &mut aram, 1);
        assert_eq!((d.kon_pending, d.koff_pending), (0, 0));
        d.write(0x4C, 0x04);
        d.write(0x4C, 0x00); // a zero write does not cancel a pending strobe
        assert_eq!(d.kon_pending, 0x04);
    }

    #[test]
    fn a_keyed_voice_publishes_envx_outx_and_endx_and_kon_clears_endx() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut d);
        run(&mut d, &mut aram, 8);
        assert_eq!(d.read(0x08), 0x7F);
        let outx = d.read(0x09);
        assert!(outx > 0 && outx < 0x80, "outx {outx:#x}");
        assert_eq!(d.read(0x7C) & 0x01, 0x01);
        d.write(0x4C, 0x01);
        run(&mut d, &mut aram, 1);
        assert_eq!(d.read(0x7C) & 0x01, 0x00);
    }

    #[test]
    fn main_output_is_mixed_then_muted_by_flg_bit_six() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut d);
        run(&mut d, &mut aram, 8);
        assert!(d.last[0] > 0 && d.last[1] > 0, "last {:?}", d.last);
        d.write(0x6C, 0x40);
        run(&mut d, &mut aram, 1);
        assert_eq!(d.last, [0, 0]);
    }

    #[test]
    fn mid_note_state_round_trips_and_continues_identically() {
        let mut a = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut a);
        run(&mut a, &mut aram, 8);
        let mut out = StateWriter::new();
        a.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let mut b = Dsp::parse(&mut input).expect("parse should succeed");
        assert_eq!(a, b);
        run(&mut a, &mut aram, 3);
        run(&mut b, &mut aram, 3);
        assert_eq!(a, b);
    }

    #[test]
    fn echo_state_round_trips_and_continues_identically() {
        let mut a = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut a);
        a.write(0x4D, 0x01); // EON: voice 0 feeds the echo
        a.write(0x6D, 0x80); // ESA: ring at $8000
        a.write(0x7D, 0x00); // EDL 0: one entry, so the FIR sees the last write
        a.write(0x0D, 0x40); // EFB: feedback
        a.write(0x7F, 0x40); // FFC7: newest tap
        run(&mut a, &mut aram, 8);
        let mut out = StateWriter::new();
        a.save(&mut out);
        let mut input = StateReader::new(out.into_bytes());
        let mut b = Dsp::parse(&mut input).expect("parse should succeed");
        let mut aram_b = aram.clone();
        assert_eq!(a, b);
        run(&mut a, &mut aram, 3);
        run(&mut b, &mut aram_b, 3);
        assert_eq!(a, b);
        assert_eq!(aram, aram_b);
    }

    #[test]
    fn echo_ring_index_wraps_at_the_latched_length() {
        let mut d = Dsp::default();
        let mut aram = silent_ram();
        d.write(0x7D, 0x01); // EDL 1: 2 KB, 512 four-byte entries
        run(&mut d, &mut aram, 511);
        assert_eq!(d.echo_index, 511);
        run(&mut d, &mut aram, 1);
        assert_eq!(d.echo_index, 0);
    }

    #[test]
    fn edl_zero_is_a_single_entry_ring() {
        let mut d = Dsp::default();
        let mut aram = silent_ram();
        d.write(0x7D, 0x00);
        run(&mut d, &mut aram, 3);
        assert_eq!(d.echo_index, 0);
        assert_eq!(d.echo_entries, 1);
    }

    #[test]
    fn echo_slot_wraps_within_16_bits() {
        let mut d = Dsp::default();
        d.write(0x6D, 0xFF);
        d.echo_index = 511;
        // $FF00 + 511 * 4 = $106FC, which wraps to $06FC.
        assert_eq!(d.echo_slot(), 0x06FC);
    }

    #[test]
    fn fir_newest_tap_scales_by_its_coefficient_and_drops_bit_zero() {
        let history = [0, 0, 0, 0, 0, 0, 0, 1001];
        let coeffs = [0, 0, 0, 0, 0, 0, 0, 64];
        assert_eq!(fir(&history, &coeffs), 1000);
    }

    #[test]
    fn fir_wraps_the_seven_older_taps_to_16_bits() {
        let mut history = [0i16; 8];
        history[0] = 16384;
        history[1] = 16384;
        let mut coeffs = [0i8; 8];
        coeffs[0] = 127;
        coeffs[1] = 127;
        // Each older term is 32512. Their sum, 65024, wraps to -512.
        assert_eq!(fir(&history, &coeffs), -512);
    }

    #[test]
    fn fir_clamps_the_newest_tap_after_the_wrapped_sum() {
        let mut history = [0i16; 8];
        history[6] = 16384;
        history[7] = 16384;
        let mut coeffs = [0i8; 8];
        coeffs[6] = 127;
        coeffs[7] = 127;
        // Older 32512 plus newest 32512 is 65024; the clamp gives 32767, then
        // bit 0 is dropped.
        assert_eq!(fir(&history, &coeffs), 32766);
    }

    #[test]
    fn echo_writes_only_voices_selected_in_eon() {
        let silent = echo_word_after(0x00, 0x00);
        let voiced = echo_word_after(0x01, 0x00);
        assert_eq!(silent, 0);
        assert!(voiced > 0 && (voiced & 1) == 0, "echo word {voiced:#x}");
    }

    #[test]
    fn flg_echo_disable_keeps_the_buffer_silent() {
        assert_eq!(echo_word_after(0x01, FLG_ECHO_WRITE_OFF), 0);
        assert!(echo_word_after(0x01, 0x00) > 0);
    }

    #[test]
    fn voice_volume_is_sample_times_volume_shifted_seven() {
        assert_eq!(mix_voice(0, 1000, 127), 992); // 127000 >> 7, not >> 8
        assert_eq!(mix_voice(0, 1000, 64), 500);
        assert_eq!(mix_voice(0, 1000, -128), -1000);
        assert_eq!(mix_voice(0, -1000, 127), -993); // -127000 / 128 rounds down
        assert_eq!(mix_voice(32000, 1000, 127), 32767); // clamp after the add
    }

    /// Like `key_voice_zero`, but leaves KON to the test.
    fn arm_voice_zero(d: &mut Dsp) {
        d.write(0x6C, 0x00);
        d.write(0x5D, 0x20);
        d.write(0x0C, 0x7F);
        d.write(0x1C, 0x7F);
        d.write(0x00, 0x7F);
        d.write(0x01, 0x7F);
        d.write(0x02, 0x00);
        d.write(0x03, 0x10);
        d.write(0x04, 0x00);
        d.write(0x05, 0x00);
        d.write(0x07, 0x7F);
    }

    #[test]
    fn kon_written_on_an_odd_sample_waits_for_the_next_poll() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        arm_voice_zero(&mut d);
        run(&mut d, &mut aram, 1); // sample 0 polls; nothing pending
        d.write(0x4C, 0x01); // written during sample 1, an odd sample
        run(&mut d, &mut aram, 1); // sample 1: no poll
        assert_eq!(d.kon_pending, 0x01);
        assert_eq!(d.read(0x08), 0, "voice must not start before the poll");
        run(&mut d, &mut aram, 1); // sample 2: poll consumes KON
        assert_eq!(d.kon_pending, 0);
        run(&mut d, &mut aram, 10); // preroll, then full level
        assert_ne!(d.read(0x08), 0);
    }

    #[test]
    fn koff_written_on_an_odd_sample_waits_for_the_next_poll() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        arm_voice_zero(&mut d);
        d.write(0x4C, 0x01);
        run(&mut d, &mut aram, 11); // sample 0 polls KON; samples now 11
        assert_eq!(d.read(0x08), 0x7F, "voice should be at full level");
        d.write(0x5C, 0x01);
        run(&mut d, &mut aram, 1); // sample 11: odd, no poll
        assert_eq!(d.koff_pending, 0x01);
        assert_eq!(d.read(0x08), 0x7F, "release must wait for the poll");
        run(&mut d, &mut aram, 1); // sample 12: poll consumes KOFF
        assert_eq!(d.koff_pending, 0);
        run(&mut d, &mut aram, 1); // sample 13 reports the level after the release step
        assert!(d.read(0x08) < 0x7F, "release should have started");
    }

    #[test]
    fn kon_written_on_a_poll_sample_is_consumed_that_sample() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        arm_voice_zero(&mut d);
        run(&mut d, &mut aram, 2); // samples 0 and 1
        d.write(0x4C, 0x01);
        run(&mut d, &mut aram, 1); // sample 2 polls
        assert_eq!(d.kon_pending, 0);
        run(&mut d, &mut aram, 10);
        assert_ne!(d.read(0x08), 0);
    }

    #[test]
    fn every_register_reads_the_same_through_its_mirror() {
        let mut d = Dsp::default();
        for reg in 0..0x80u8 {
            d.regs[usize::from(reg)] = reg.wrapping_mul(37).wrapping_add(11);
            assert_eq!(d.read(reg | 0x80), d.read(reg), "register {reg:#04x}");
        }
    }

    #[test]
    fn writes_through_the_mirror_never_change_the_register_file() {
        let mut d = Dsp::default();
        for reg in 0..0x80u8 {
            d.regs[usize::from(reg)] = reg.wrapping_mul(37).wrapping_add(11);
        }
        let before: Vec<u8> = (0..0x80u8).map(|reg| d.read(reg)).collect();
        for reg in 0..0x80u8 {
            d.write(reg | 0x80, 0xFF);
        }
        let after: Vec<u8> = (0..0x80u8).map(|reg| d.read(reg)).collect();
        assert_eq!(before, after);
        // $CC (KON mirror) and $DC (KOFF mirror) must not latch anything.
        assert_eq!((d.kon_pending, d.koff_pending), (0, 0));
    }

    #[test]
    fn each_sample_queues_one_frame_and_the_last_frame_is_last() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        key_voice_zero(&mut d);
        run(&mut d, &mut aram, 20);
        let last = d.last;
        let out = d.take_audio();
        assert!(out.len().is_multiple_of(4));
        let frames = out.len() / 4;
        assert_eq!(frames, 20);
        let left = (frames - 1) * 2;
        let right = frames * 2 + (frames - 1) * 2;
        assert_eq!(i16::from_le_bytes([out[left], out[left + 1]]), last[0]);
        assert_eq!(i16::from_le_bytes([out[right], out[right + 1]]), last[1]);
        assert!(d.take_audio().is_empty());
    }

    #[test]
    fn muted_output_queues_silence() {
        let mut d = Dsp::default();
        let mut aram = sample_ram();
        d.write(0x4C, 0x01);
        run(&mut d, &mut aram, 5);
        let out = d.take_audio();
        assert_eq!(out.len(), 5 * 4);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn queued_audio_is_not_part_of_equality() {
        let mut a = Dsp::default();
        let mut aram = silent_ram();
        run(&mut a, &mut aram, 4);
        let mut drained = a.clone();
        assert_eq!(drained.take_audio().len(), 16);
        assert_eq!(a, drained);
        assert_eq!(a.take_audio().len(), 16, "the original keeps its queue");
    }

    /// Saved bytes of a `Dsp`. Counted from the end of the chunk: echo history
    /// (32 bytes), echo_entries (2), echo_index (2), the last pair (4),
    /// samples (8), koff (1), kon (1), noise (2).
    fn saved(d: &Dsp) -> Vec<u8> {
        let mut out = StateWriter::new();
        d.save(&mut out);
        out.into_bytes()
    }

    fn parses(bytes: Vec<u8>) -> bool {
        Dsp::parse(&mut StateReader::new(bytes)).is_ok()
    }

    #[test]
    fn parse_rejects_a_zero_length_echo_ring() {
        let mut bytes = saved(&Dsp::default());
        assert!(
            parses(bytes.clone()),
            "positive control: a default state parses"
        );
        let n = bytes.len();
        bytes[n - 34..n - 32].copy_from_slice(&0u16.to_le_bytes());
        assert!(!parses(bytes));
    }

    #[test]
    fn parse_rejects_an_echo_index_past_the_ring() {
        let mut bytes = saved(&Dsp::default());
        assert!(
            parses(bytes.clone()),
            "positive control: a default state parses"
        );
        let n = bytes.len();
        // echo_entries is 1 in a default state, so index 1 is past the ring.
        bytes[n - 36..n - 34].copy_from_slice(&1u16.to_le_bytes());
        assert!(!parses(bytes));
    }

    #[test]
    fn parse_rejects_noise_above_fifteen_bits() {
        let mut bytes = saved(&Dsp::default());
        assert!(
            parses(bytes.clone()),
            "positive control: a default state parses"
        );
        let n = bytes.len();
        bytes[n - 52..n - 50].copy_from_slice(&0x8000u16.to_le_bytes());
        assert!(!parses(bytes));
    }
}
