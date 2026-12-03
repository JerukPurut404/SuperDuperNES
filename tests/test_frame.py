"""Frame timing through the bindings: scanlines, V/H-blank flags, timer IRQs."""

from sdnes import Machine

LINE = 1364
VBLANK = 225 * LINE
NMITIMEN = 0x004200
RDNMI = 0x004210
HVBJOY = 0x004212
TIMEUP = 0x004211
HTIME_LOW = 0x004207
VTIME_LOW = 0x004209


def test_hvbjoy_shows_vblank_from_line_225_and_clears_on_line_zero():
    m = Machine()
    m.start_video()
    m.idle(VBLANK - 1)
    assert (m.peek(HVBJOY) & 0x80) == 0
    m.idle(2)
    assert (m.peek(HVBJOY) & 0x80) == 0x80
    m.idle(262 * LINE - m.clock())
    assert (m.peek(HVBJOY) & 0x80) == 0


def test_rdnmi_flag_is_set_in_vblank_and_read_clears_it():
    m = Machine()
    m.start_video()
    m.idle(VBLANK + 1)
    assert m.read(RDNMI) == 0x82  # flag plus CPU version 2
    assert m.read(RDNMI) == 0x02  # the first read cleared the flag


def test_scanlines_start_every_1364_clocks():
    m = Machine()
    m.start_video()
    events = m.idle(3 * LINE + 1)
    starts = [at for at, kind in events if kind == 0]  # 0 = ScanlineStart
    assert starts == [0, LINE, 2 * LINE, 3 * LINE]


def test_h_timer_sets_timeup_at_its_dot():
    m = Machine()
    m.write(HTIME_LOW, 100)
    m.write(NMITIMEN, 0x10)  # H-timer IRQ
    m.start_video()
    line_start = ((m.clock() + LINE - 1) // LINE) * LINE  # next line boundary
    m.idle(line_start + 100 * 4 - 1 - m.clock())
    assert m.peek(TIMEUP) == 0
    m.idle(1)
    assert m.peek(TIMEUP) == 0x80