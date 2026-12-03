//! System registers at $4200–$421F: NMI and IRQ control, status flags,
//! auto-joypad results, and MEMSEL ($420D).
//!
//! This module holds the rules only. It does not know about the bus or the
//! scheduler. The bus will route addresses here, and the event handler will
//! turn each returned `Requests` into `cpu.nmi_pending` / `cpu.irq_pending`.
//!
//! Everything marked ASSUMPTION comes from memory and is not yet checked
//! against a datasheet.

use crate::state::{StateError, StateReader, StateWriter};

pub const NMITIMEN: u16 = 0x4200;
pub const HTIME_LOW: u16 = 0x4207;
pub const HTIME_HIGH: u16 = 0x4208;
pub const VTIME_LOW: u16 = 0x4209;
pub const VTIME_HIGH: u16 = 0x420A;
pub const RDNMI: u16 = 0x4210;
pub const TIMEUP: u16 = 0x4211;
pub const HVBJOY: u16 = 0x4212;
pub const JOY_FIRST: u16 = 0x4218;
pub const JOY_LAST: u16 = 0x421F;
/// Write-only. Bit 0 selects FastROM timing for banks $80–$FF.
pub const MEMSEL: u16 = 0x420D;

/// RDNMI bits 3–0: CPU version. ASSUMPTION: 2.
const CPU_VERSION: u8 = 0x02;
/// The H and V compare values are 9 bits wide.
const TIMER_MASK: u16 = 0x01FF;

/// Interrupt lines asserted by one register access or video event.
#[must_use = "an NMI or IRQ request does nothing unless it is passed to the CPU"]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Requests {
    pub nmi: bool,
    pub irq: bool,
}

impl Requests {
    /// Keeps a request from either side.
    pub fn merge(self, other: Requests) -> Requests {
        Requests {
            nmi: self.nmi || other.nmi,
            irq: self.irq || other.irq,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SysRegs {
    /// $4200 as last written.
    nmitimen: u8,
    /// H compare value, $4207/$4208 (9 bits).
    htime: u16,
    /// V compare value, $4209/$420A (9 bits).
    vtime: u16,
    /// RDNMI bit 7. Set at vblank start; cleared by reading $4210 or at vblank end.
    nmi_flag: bool,
    /// TIMEUP bit 7. Set when a timer IRQ fires; cleared by reading $4211.
    irq_flag: bool,
    /// HVBJOY bit 7.
    in_vblank: bool,
    /// HVBJOY bit 6.
    in_hblank: bool,
    /// Live pad state from the frontend, in joypad bit layout (B = bit 15).
    buttons: [u16; 4],
    /// Auto-read results shown at $4218–$421F.
    joy: [u16; 4],
    /// MEMSEL bit 0. True means the CPU may use FastROM timing (if the header allows it).
    memsel: bool,
}

impl SysRegs {
    fn nmi_enabled(&self) -> bool {
        (self.nmitimen & 0x80) != 0
    }

    /// NMITIMEN bits 5–4: 0 off, 1 H, 2 V, 3 H and V.
    fn irq_mode(&self) -> u8 {
        (self.nmitimen >> 4) & 0x03
    }

    fn auto_joypad(&self) -> bool {
        (self.nmitimen & 0x01) != 0
    }

    /// Reads a register without side effects. `None` means this block does not
    /// answer at that address, so the bus returns open bus.
    pub fn peek(&self, addr: u16) -> Option<u8> {
        match addr {
            RDNMI => Some((u8::from(self.nmi_flag) << 7) | CPU_VERSION),
            TIMEUP => Some(u8::from(self.irq_flag) << 7),
            HVBJOY => Some((u8::from(self.in_vblank) << 7) | (u8::from(self.in_hblank) << 6)),
            JOY_FIRST..=JOY_LAST => {
                let pad = usize::from((addr - JOY_FIRST) / 2);
                let [low, high] = self.joy[pad].to_le_bytes();
                Some(if (addr & 1) == 0 { low } else { high })
            }
            _ => None,
        }
    }

    /// Reads a register as the CPU sees it. Reading RDNMI or TIMEUP clears its flag.
    pub fn read(&mut self, addr: u16) -> Option<u8> {
        let value = self.peek(addr)?;
        match addr {
            RDNMI => self.nmi_flag = false,
            TIMEUP => self.irq_flag = false,
            _ => {}
        }
        Some(value)
    }

    /// Handles a CPU write. Writes to addresses outside this block do nothing.
    pub fn write(&mut self, addr: u16, value: u8) -> Requests {
        match addr {
            NMITIMEN => {
                let was_enabled = self.nmi_enabled();
                self.nmitimen = value;
                // ASSUMPTION: switching NMI on while RDNMI's flag is already set fires at once.
                let fires_now = !was_enabled && self.nmi_enabled() && self.nmi_flag;
                Requests {
                    nmi: fires_now,
                    irq: false,
                }
            }
            HTIME_LOW => {
                self.htime = (self.htime & 0x0100) | u16::from(value);
                Requests::default()
            }
            HTIME_HIGH => {
                self.htime = (self.htime & 0x00FF) | (u16::from(value & 1) << 8);
                Requests::default()
            }
            VTIME_LOW => {
                self.vtime = (self.vtime & 0x0100) | u16::from(value);
                Requests::default()
            }
            VTIME_HIGH => {
                self.vtime = (self.vtime & 0x00FF) | (u16::from(value & 1) << 8);
                Requests::default()
            }
            MEMSEL => {
                self.memsel = (value & 0x01) != 0;
                Requests::default()
            }
            _ => Requests::default(),
        }
    }

    /// Vblank starts: sets the flags, latches auto-joypad input, and requests an NMI if enabled.
    pub fn on_vblank_start(&mut self) -> Requests {
        self.nmi_flag = true;
        self.in_vblank = true;
        if self.auto_joypad() {
            // ASSUMPTION: auto-read finishes instantly, so the busy bit is never set.
            self.joy = self.buttons;
        }
        Requests {
            nmi: self.nmi_enabled(),
            irq: false,
        }
    }

    /// Vblank ends: clears the flags that belong to vblank.
    pub fn on_vblank_end(&mut self) {
        self.in_vblank = false;
        self.nmi_flag = false;
    }

    pub fn on_hblank_start(&mut self) {
        self.in_hblank = true;
    }

    pub fn on_scanline_start(&mut self) {
        self.in_hblank = false;
    }

    /// A timer compare matched. Sets TIMEUP and requests an IRQ if IRQs are enabled.
    pub fn on_timer_match(&mut self) -> Requests {
        if self.irq_mode() == 0 {
            return Requests::default();
        }
        self.irq_flag = true;
        Requests {
            nmi: false,
            irq: true,
        }
    }

    /// True when the compare registers say a timer IRQ belongs at this point of the frame.
    /// ASSUMPTION: H matches at dot == HTIME; V matches at dot 0 of line VTIME.
    pub fn timer_matches(&self, line: u16, dot: u16) -> bool {
        match self.irq_mode() {
            1 => dot == self.htime,
            2 => line == self.vtime && dot == 0,
            3 => line == self.vtime && dot == self.htime,
            _ => false,
        }
    }

    /// The dot where an H-timer compare can match, or None when H timing is off.
    /// The frame clock uses this to schedule the match point on each line.
    pub fn h_compare_dot(&self) -> Option<u16> {
        match self.irq_mode() {
            1 | 3 => Some(self.htime),
            _ => None,
        }
    }

    /// MEMSEL bit 0. The bus combines this with the header's FastROM bit.
    pub fn memsel(&self) -> bool {
        self.memsel
    }

    /// Sets the live state of one pad (0–3) from the frontend.
    pub fn set_buttons(&mut self, pad: usize, bits: u16) {
        if let Some(slot) = self.buttons.get_mut(pad) {
            *slot = bits;
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.put_u8(self.nmitimen);
        w.put_u16(self.htime);
        w.put_u16(self.vtime);
        w.put_bool(self.nmi_flag);
        w.put_bool(self.irq_flag);
        w.put_bool(self.in_vblank);
        w.put_bool(self.in_hblank);
        for word in self.buttons.iter().chain(self.joy.iter()) {
            w.put_u16(*word);
        }
        w.put_bool(self.memsel);
    }

    /// Reads a saved block into a new value. The caller swaps it in only after
    /// the whole save has parsed, so a bad file leaves the machine unchanged.
    pub fn parse(r: &mut StateReader) -> Result<Self, StateError> {
        let nmitimen = r.get_u8()?;
        let htime = r.get_u16()?;
        let vtime = r.get_u16()?;
        let nmi_flag = r.get_bool()?;
        let irq_flag = r.get_bool()?;
        let in_vblank = r.get_bool()?;
        let in_hblank = r.get_bool()?;
        let buttons = [r.get_u16()?, r.get_u16()?, r.get_u16()?, r.get_u16()?];
        let joy = [r.get_u16()?, r.get_u16()?, r.get_u16()?, r.get_u16()?];
        let memsel = r.get_bool()?;
        if htime > TIMER_MASK || vtime > TIMER_MASK {
            return Err(StateError::BadValue);
        }
        Ok(Self {
            nmitimen,
            htime,
            vtime,
            nmi_flag,
            irq_flag,
            in_vblank,
            in_hblank,
            buttons,
            joy,
            memsel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_on_reads_no_flags_and_cpu_version() {
        let regs = SysRegs::default();
        assert_eq!(regs.peek(RDNMI), Some(CPU_VERSION));
        assert_eq!(regs.peek(TIMEUP), Some(0));
        assert_eq!(regs.peek(HVBJOY), Some(0));
    }

    #[test]
    fn vblank_raises_nmi_only_when_enabled() {
        let mut regs = SysRegs::default();
        assert_eq!(
            regs.on_vblank_start(),
            Requests {
                nmi: false,
                irq: false
            }
        );
        assert_eq!(regs.peek(RDNMI), Some(0x80 | CPU_VERSION));
        regs.on_vblank_end();
        assert_eq!(regs.write(NMITIMEN, 0x80), Requests::default());
        assert_eq!(
            regs.on_vblank_start(),
            Requests {
                nmi: true,
                irq: false
            }
        );
    }

    #[test]
    fn enabling_nmi_during_vblank_fires_at_once() {
        let mut regs = SysRegs::default();
        let _ = regs.on_vblank_start();
        assert_eq!(
            regs.write(NMITIMEN, 0x80),
            Requests {
                nmi: true,
                irq: false
            }
        );
    }

    #[test]
    fn enabling_nmi_before_vblank_waits_for_it() {
        let mut regs = SysRegs::default();
        assert_eq!(regs.write(NMITIMEN, 0x80), Requests::default());
        assert_eq!(
            regs.on_vblank_start(),
            Requests {
                nmi: true,
                irq: false
            }
        );
    }

    #[test]
    fn rdnmi_read_clears_the_flag_but_keeps_the_version() {
        let mut regs = SysRegs::default();
        let _ = regs.on_vblank_start();
        assert_eq!(regs.read(RDNMI), Some(0x80 | CPU_VERSION));
        assert_eq!(regs.read(RDNMI), Some(CPU_VERSION));
    }

    #[test]
    fn vblank_end_clears_flag_and_vblank_bit() {
        let mut regs = SysRegs::default();
        let _ = regs.on_vblank_start();
        assert_eq!(regs.peek(HVBJOY), Some(0x80));
        regs.on_vblank_end();
        assert_eq!(regs.peek(HVBJOY), Some(0));
        assert_eq!(regs.peek(RDNMI), Some(CPU_VERSION));
    }

    #[test]
    fn hvbjoy_reports_hblank_separately() {
        let mut regs = SysRegs::default();
        regs.on_hblank_start();
        assert_eq!(regs.peek(HVBJOY), Some(0x40));
        regs.on_scanline_start();
        assert_eq!(regs.peek(HVBJOY), Some(0));
    }

    #[test]
    fn timer_irq_is_ignored_when_irqs_are_off() {
        let mut regs = SysRegs::default();
        assert_eq!(regs.on_timer_match(), Requests::default());
        assert_eq!(regs.read(TIMEUP), Some(0));
    }

    #[test]
    fn timeup_read_clears_the_irq_flag() {
        let mut regs = SysRegs::default();
        let _ = regs.write(NMITIMEN, 0x10);
        assert_eq!(
            regs.on_timer_match(),
            Requests {
                nmi: false,
                irq: true
            }
        );
        assert_eq!(regs.read(TIMEUP), Some(0x80));
        assert_eq!(regs.read(TIMEUP), Some(0x00));
    }

    #[test]
    fn timer_matches_follow_the_irq_mode() {
        let mut regs = SysRegs::default();
        let _ = regs.write(HTIME_LOW, 100);
        let _ = regs.write(VTIME_LOW, 7);

        // H only: any line, at dot == HTIME.
        let _ = regs.write(NMITIMEN, 0x10);
        assert!(regs.timer_matches(3, 100));
        assert!(!regs.timer_matches(7, 0));

        // V only: line == VTIME, at dot 0.
        let _ = regs.write(NMITIMEN, 0x20);
        assert!(regs.timer_matches(7, 0));
        assert!(!regs.timer_matches(7, 100));
        assert!(!regs.timer_matches(3, 0));

        // H and V together.
        let _ = regs.write(NMITIMEN, 0x30);
        assert!(regs.timer_matches(7, 100));
        assert!(!regs.timer_matches(7, 0));
        assert!(!regs.timer_matches(3, 100));

        // Off.
        let _ = regs.write(NMITIMEN, 0x00);
        assert!(!regs.timer_matches(7, 100));
    }

    #[test]
    fn timer_compare_values_take_nine_bits() {
        let mut regs = SysRegs::default();
        let _ = regs.write(HTIME_LOW, 0xFF);
        let _ = regs.write(HTIME_HIGH, 0x01);
        let _ = regs.write(NMITIMEN, 0x10);
        assert!(regs.timer_matches(0, 0x1FF));

        // Only bit 0 of the high write counts.
        let _ = regs.write(HTIME_HIGH, 0xFE);
        assert!(regs.timer_matches(0, 0xFF));
        assert!(!regs.timer_matches(0, 0x1FF));
    }

    #[test]
    fn auto_joypad_latches_at_vblank_only_when_enabled() {
        let mut regs = SysRegs::default();
        regs.set_buttons(0, 0xA5C3);
        let _ = regs.on_vblank_start();
        assert_eq!(regs.peek(JOY_FIRST), Some(0));
        regs.on_vblank_end();

        let _ = regs.write(NMITIMEN, 0x01);
        regs.set_buttons(3, 0x1234);
        let _ = regs.on_vblank_start();
        assert_eq!(regs.peek(0x4218), Some(0xC3));
        assert_eq!(regs.peek(0x4219), Some(0xA5));
        assert_eq!(regs.peek(0x421E), Some(0x34));
        assert_eq!(regs.peek(JOY_LAST), Some(0x12));
    }

    #[test]
    fn write_only_and_unmapped_addresses_are_not_ours() {
        let regs = SysRegs::default();
        assert_eq!(regs.peek(NMITIMEN), None);
        assert_eq!(regs.peek(0x4202), None);
        assert_eq!(regs.peek(0x4220), None);
    }

    #[test]
    fn memsel_write_sets_bit_zero_and_reads_as_open_bus() {
        let mut regs = SysRegs::default();
        assert!(!regs.memsel());
        let _ = regs.write(MEMSEL, 0x01);
        assert!(regs.memsel());
        // MEMSEL is write-only, so a read gets open bus.
        assert_eq!(regs.peek(MEMSEL), None);
        // Only bit 0 counts.
        let _ = regs.write(MEMSEL, 0xFE);
        assert!(!regs.memsel());
    }

    #[test]
    fn memsel_survives_save_and_parse() {
        let mut regs = SysRegs::default();
        let _ = regs.write(MEMSEL, 0x01);
        let mut w = StateWriter::new();
        regs.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        let loaded = SysRegs::parse(&mut r).expect("valid save");
        assert!(loaded.memsel());
    }

    #[test]
    fn save_and_parse_round_trip() {
        let mut regs = SysRegs::default();
        let _ = regs.write(NMITIMEN, 0xB1);
        let _ = regs.write(HTIME_LOW, 0x20);
        let _ = regs.write(VTIME_HIGH, 0x01);
        let _ = regs.on_vblank_start();
        let _ = regs.on_timer_match();
        regs.set_buttons(2, 0x4321);
        let mut w = StateWriter::new();
        regs.save(&mut w);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(SysRegs::parse(&mut r), Ok(regs));
    }

    #[test]
    fn parse_rejects_timer_values_past_nine_bits() {
        let mut w = StateWriter::new();
        SysRegs::default().save(&mut w);
        let mut bytes = w.into_bytes();
        // htime is the u16 at bytes 1–2, little-endian: 0x0200 is past 9 bits.
        bytes[1] = 0x00;
        bytes[2] = 0x02;
        let mut r = StateReader::new(bytes);
        assert_eq!(SysRegs::parse(&mut r), Err(StateError::BadValue));
    }

    #[test]
    fn requests_merge_keeps_either_line() {
        let nmi = Requests {
            nmi: true,
            irq: false,
        };
        let irq = Requests {
            nmi: false,
            irq: true,
        };
        assert_eq!(
            nmi.merge(irq),
            Requests {
                nmi: true,
                irq: true
            }
        );
        assert_eq!(nmi.merge(Requests::default()), nmi);
    }
}
