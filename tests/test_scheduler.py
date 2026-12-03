"""Event ordering and determinism, through the bindings."""
import pytest
import sdnes

SCANLINE_START, HBLANK, VBLANK = 0, 1, 2


def test_events_fire_in_time_order_with_insertion_tiebreak():
    m = sdnes.Machine()
    m.schedule(30, HBLANK)
    m.schedule(10, SCANLINE_START)
    m.schedule(10, VBLANK)  # same time, scheduled later, so it fires later
    fired = m.idle(100)
    assert fired == [(10, SCANLINE_START), (10, VBLANK), (30, HBLANK)]
    assert m.clock() == 100


def test_events_beyond_the_window_wait():
    m = sdnes.Machine()
    m.schedule(50, VBLANK)
    assert m.idle(49) == []
    assert m.idle(1) == [(50, VBLANK)]


def test_idle_advances_clock_exactly():
    m = sdnes.Machine()
    m.idle(12345)
    assert m.clock() == 12345


def test_unknown_event_kind_is_rejected():
    m = sdnes.Machine()
    with pytest.raises(ValueError):
        m.schedule(5, 99)