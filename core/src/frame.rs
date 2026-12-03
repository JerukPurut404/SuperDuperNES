//! Frame timing: scanline starts, H-blank, V-blank, and timer compare points.
//!
//! Each event sits on the master clock. Its line and dot come from its
//! scheduled time (`at`), not from the clock when it was handled. So no line
//! counter has to be saved in a state.
//!
//! `start_video` places the first ScanlineStart. Each one schedules the next,
//! so the frame clock runs until the scheduler is cleared. `Machine::new` and
//! `load_rom` do not start it.
//!
//! ASSUMPTION: 1364 master clocks per line (341 dots x 4), 262 lines per frame,
//! V-blank from line 225, H-blank from dot 274. Real hardware alternates short
//! and long lines in some modes; that is not modeled.

use crate::machine::Machine;
use crate::scheduler::EventKind;

const DOT_CLOCKS: u64 = 4;
const DOTS_PER_LINE: u16 = 341;
/// 341 dots x 4 master clocks.
pub const LINE_CLOCKS: u64 = 1364;
pub const LINES_PER_FRAME: u16 = 262;
pub const VBLANK_LINE: u16 = 225;
pub const HBLANK_DOT: u16 = 274;

/// The line an event belongs to, from its scheduled time.
fn line_of(at: u64) -> u16 {
    ((at / LINE_CLOCKS) % u64::from(LINES_PER_FRAME)) as u16
}

/// The dot within its line, from its scheduled time.
fn dot_of(at: u64) -> u16 {
    ((at % LINE_CLOCKS) / DOT_CLOCKS) as u16
}

impl Machine {
    /// Starts the frame clock at the next scanline boundary.
    /// Call once after loading a ROM, before the first frame runs.
    pub fn start_video(&mut self) {
        let next_line = self.bus.clock.div_ceil(LINE_CLOCKS) * LINE_CLOCKS;
        self.scheduler.schedule(next_line, EventKind::ScanlineStart);
    }

    pub(crate) fn on_scanline_start(&mut self, at: u64) {
        let line = line_of(at);

        // Keep the frame clock running: the next line starts one line later.
        self.scheduler
            .schedule(at + LINE_CLOCKS, EventKind::ScanlineStart);
        // H-blank starts at a fixed dot on every line.
        self.scheduler
            .schedule(at + u64::from(HBLANK_DOT) * DOT_CLOCKS, EventKind::Hblank);

        self.bus.sysregs.on_scanline_start();
        if line == 0 {
            self.bus.sysregs.on_vblank_end();
        }
        if line == VBLANK_LINE {
            self.scheduler.schedule(at, EventKind::Vblank);
        }

        // An H compare can match at any dot, so it gets its own Hblank event.
        // Dot 274 already has one, so it is skipped here.
        if let Some(dot) = self
            .bus
            .sysregs
            .h_compare_dot()
            .filter(|&d| d != HBLANK_DOT && d < DOTS_PER_LINE)
        {
            self.scheduler
                .schedule(at + u64::from(dot) * DOT_CLOCKS, EventKind::Hblank);
        }

        // Dot 0 covers V-only timers (match at dot 0 of the line) and H = 0.
        self.check_timer(line, 0);
    }

    pub(crate) fn on_hblank(&mut self, at: u64) {
        let dot = dot_of(at);
        if dot == HBLANK_DOT {
            self.bus.sysregs.on_hblank_start();
        }
        self.check_timer(line_of(at), dot);
    }

    pub(crate) fn on_vblank(&mut self) {
        let requests = self.bus.sysregs.on_vblank_start();
        self.apply_requests(requests);
    }

    /// Raises a timer IRQ if the compare registers match this line and dot.
    fn check_timer(&mut self, line: u16, dot: u16) {
        if self.bus.sysregs.timer_matches(line, dot) {
            let requests = self.bus.sysregs.on_timer_match();
            self.apply_requests(requests);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysregs::{HTIME_LOW, HVBJOY, NMITIMEN, RDNMI, TIMEUP, VTIME_LOW};

    /// Reads a register without costing time.
    fn peek(m: &Machine, addr: u16) -> u8 {
        m.bus.peek(u32::from(addr))
    }

    fn vblank_clock() -> u64 {
        u64::from(VBLANK_LINE) * LINE_CLOCKS
    }

    #[test]
    fn line_and_dot_come_from_the_scheduled_time() {
        assert_eq!(line_of(vblank_clock()), VBLANK_LINE);
        assert_eq!(
            dot_of(vblank_clock() + u64::from(HBLANK_DOT) * DOT_CLOCKS),
            HBLANK_DOT
        );
        assert_eq!(line_of(u64::from(LINES_PER_FRAME) * LINE_CLOCKS), 0);
    }

    #[test]
    fn line_clocks_match_dots() {
        assert_eq!(LINE_CLOCKS, DOT_CLOCKS * u64::from(DOTS_PER_LINE));
    }

    #[test]
    fn scanlines_start_every_1364_clocks() {
        let mut m = Machine::new();
        m.start_video();
        let fired = m.idle(2 * LINE_CLOCKS + 1);
        let starts: Vec<u64> = fired
            .iter()
            .filter(|(_, kind)| *kind == EventKind::ScanlineStart)
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(starts, vec![0, 1364, 2728]);
    }

    #[test]
    fn hblank_flag_starts_at_dot_274_and_clears_at_the_next_line() {
        let mut m = Machine::new();
        m.start_video();
        m.idle(u64::from(HBLANK_DOT) * DOT_CLOCKS + 1);
        assert_eq!(peek(&m, HVBJOY) & 0x40, 0x40);

        let now = m.clock();
        m.idle(LINE_CLOCKS + 1 - now);
        assert_eq!(peek(&m, HVBJOY) & 0x40, 0);
    }

    #[test]
    fn vblank_sets_flags_and_line_zero_clears_them() {
        let mut m = Machine::new();
        m.start_video();
        m.idle(vblank_clock() + 1);
        assert_eq!(peek(&m, HVBJOY) & 0x80, 0x80);
        assert_eq!(peek(&m, RDNMI) & 0x80, 0x80);

        let frame_end = u64::from(LINES_PER_FRAME) * LINE_CLOCKS;
        let now = m.clock();
        m.idle(frame_end + 1 - now);
        assert_eq!(peek(&m, HVBJOY) & 0x80, 0);
        assert_eq!(peek(&m, RDNMI) & 0x80, 0);
    }

    #[test]
    fn h_timer_sets_timeup_at_its_dot() {
        let mut m = Machine::new();
        let _ = m.bus.sysregs.write(HTIME_LOW, 100);
        let _ = m.bus.sysregs.write(NMITIMEN, 0x10);
        m.start_video();
        m.idle(100 * DOT_CLOCKS - 1);
        assert_eq!(peek(&m, TIMEUP), 0);
        m.idle(1);
        assert_eq!(peek(&m, TIMEUP), 0x80);
    }

    #[test]
    fn v_timer_sets_timeup_at_the_start_of_its_line() {
        let mut m = Machine::new();
        let _ = m.bus.sysregs.write(VTIME_LOW, 3);
        let _ = m.bus.sysregs.write(NMITIMEN, 0x20);
        m.start_video();
        m.idle(3 * LINE_CLOCKS - 1);
        assert_eq!(peek(&m, TIMEUP), 0);
        m.idle(1);
        assert_eq!(peek(&m, TIMEUP), 0x80);
    }
}
