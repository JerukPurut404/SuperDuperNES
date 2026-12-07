//! Frame timing: scanline starts, H-blank, V-blank, timer compare points,
//! and the drawing of each visible line.
//!
//! Each event sits on the master clock. Its line and dot come from its
//! scheduled time (`at`), not from the clock when it was handled. So no line
//! counter has to be saved in a state.
//!
//! `start_video` places the first ScanlineStart. Each one schedules the next,
//! so the frame clock runs until the scheduler is cleared. `Machine::new` and
//! `load_rom` do not start it.
//!
//! Lines 0 to 223 are drawn at their ScanlineStart, from the register and
//! VRAM state at that moment. A write made during a line shows on the next line.
//!
//! ASSUMPTION: 1364 master clocks per line (341 dots x 4), 262 lines per frame,
//! V-blank from line 225, H-blank from dot 274. Real hardware alternates short
//! and long lines in some modes; that is not modeled.

use crate::machine::Machine;
use crate::ppu::render::FB_HEIGHT;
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
    /// Starts the frame clock at the next scanline boundary. Calling it while
    /// the clock is already running does nothing.
    pub fn start_video(&mut self) {
        // A second chain would run every line twice and run HDMA twice per line.
        if self.scheduler.contains(EventKind::ScanlineStart) {
            return;
        }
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
        self.bus.apu.catch_up(at);

        self.bus.sysregs.on_scanline_start();
        if line == 0 {
            self.bus.sysregs.on_vblank_end();
            self.bus.ppu.set_in_vblank(false);
            // A new frame restarts every enabled HDMA table.
            self.hdma_init();
        }
        if line == VBLANK_LINE {
            self.scheduler.schedule(at, EventKind::Vblank);
            self.bus.ppu.set_in_vblank(true);
        }

        // Draw the line from the state at this moment. Line 0 needs its HDMA
        // transfers first. Other lines got theirs at the previous H-blank.
        let row = usize::from(line);
        if row < FB_HEIGHT {
            if row == 0 {
                self.run_hdma_line();
            }
            self.bus.ppu.render_line(row);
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
        let line = line_of(at);
        let dot = dot_of(at);
        if dot == HBLANK_DOT {
            self.bus.sysregs.on_hblank_start();
            // This H-blank prepares the next line's HDMA. On line 223 the next
            // line is not drawn, but the zero terminator is still read here.
            if usize::from(line) < FB_HEIGHT {
                self.run_hdma_line();
            }
        }
        self.check_timer(line, dot);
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
    use crate::ppu::render::FB_WIDTH;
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
    fn calling_start_video_twice_keeps_one_frame_clock() {
        let mut m = Machine::new();
        m.start_video();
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

    #[test]
    fn visible_lines_draw_and_vblank_opens_video_writes() {
        // Register addresses are repeated here because the ppu module keeps
        // its constants private.
        const INIDISP: u16 = 0x2100;
        const CGADD: u16 = 0x2121;
        const CGDATA: u16 = 0x2122;
        const VMADDL: u16 = 0x2116;
        const VMDATAL: u16 = 0x2118;

        let mut m = Machine::new();
        m.start_video();
        m.bus.ppu.write(INIDISP, 0x0F); // screen on, full brightness
        m.bus.ppu.write(CGADD, 0);
        m.bus.ppu.write(CGDATA, 0x1F); // backdrop: pure red
        m.bus.ppu.write(CGDATA, 0x00);

        // Line 10 is drawn during the visible part of the frame.
        m.idle(10 * LINE_CLOCKS + 1);
        let row = 10 * FB_WIDTH * 2;
        assert_eq!(&m.bus.ppu.framebuffer()[row..row + 2], &[0x1F, 0x00]);

        // VRAM writes are refused while the screen is being drawn.
        m.bus.ppu.write(VMADDL, 0);
        m.bus.ppu.write(VMDATAL, 0xAA);
        assert_eq!(m.bus.ppu.vram()[0], 0);

        // Line 225 starts V-blank, and the write goes through.
        let now = m.clock();
        m.idle(vblank_clock() + 1 - now);
        m.bus.ppu.write(VMADDL, 0);
        m.bus.ppu.write(VMDATAL, 0xAA);
        assert_eq!(m.bus.ppu.vram()[0], 0xAA);
    }

    /// The zero terminator is read at line 223's H-blank, which clears the
    /// channel. Line 0 starts at the next frame boundary after `start_video`,
    /// so the test waits for that boundary before timing anything.
    #[test]
    fn hdma_terminator_is_read_at_the_h_blank_of_line_223() {
        // Channel 0, direct mode, B bus $2126 (WH0), table at $7E:0200.
        // Two hold entries (count $70, bit 7 clear) of 112 lines cover lines 0
        // to 223. The zero terminator is the entry for line 224.
        let mut m = Machine::new();
        m.bus.write(0x00_4300, 0x00);
        m.bus.write(0x00_4301, 0x26);
        m.bus.write(0x00_4302, 0x00);
        m.bus.write(0x00_4303, 0x02);
        m.bus.write(0x00_4304, 0x7E);
        for (addr, byte) in [
            (0x7E_0200, 0x70),
            (0x7E_0201, 0x20),
            (0x7E_0202, 0x70),
            (0x7E_0203, 0x21),
            (0x7E_0204, 0x00),
        ] {
            m.bus.write(addr, byte);
        }
        m.bus.write(0x00_420C, 0x01);
        m.start_video();
        // Wait for the frame boundary where line 0 starts.
        let frame = u64::from(LINES_PER_FRAME) * LINE_CLOCKS;
        let now = m.clock();
        m.idle(now.div_ceil(frame) * frame - now);
        // Past line 222's H-blank, the second entry is still active.
        m.idle(222 * LINE_CLOCKS + u64::from(HBLANK_DOT) * DOT_CLOCKS + 1);
        assert_eq!(m.bus.dma.hdma_running & 0x01, 0x01);
        // Past line 223's H-blank, the terminator has cleared channel 0.
        m.idle(LINE_CLOCKS);
        assert_eq!(m.bus.dma.hdma_running & 0x01, 0x00);
    }
}
