import pytest
import sdnes

LINE = 1364
VBLANK = 225 * LINE
NMITIMEN = 0x004200
JOY1L = 0x004218
JOY1H = 0x004219
A = 1 << 7
RIGHT = 1 << 8


def test_auto_joypad_latches_buttons_at_vblank():
    m = sdnes.Machine()
    m.write(NMITIMEN, 0x01)  # auto-joypad enable
    m.set_buttons(0, A | RIGHT)
    m.start_video()
    m.idle(VBLANK + 1)
    assert m.peek(JOY1L) == 0x80  # A is bit 7 of the low byte
    assert m.peek(JOY1H) == 0x01  # Right is bit 0 of the high byte


def test_out_of_range_pad_is_rejected():
    m = sdnes.Machine()
    with pytest.raises(ValueError):
        m.set_buttons(4, 0)