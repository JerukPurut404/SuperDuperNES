"""Save-state round trips and rejection of bad input, through the bindings."""
import pytest
import sdnes


def make_rom(size: int) -> bytes:
    return bytes((i >> 8) & 0xFF for i in range(size))


def test_round_trip_restores_memory_clock_and_bytes():
    a = sdnes.Machine()
    a.write(0x7E1000, 0x42)
    a.idle(777)
    blob = a.save_state()
    assert blob[:8] == b"SDNESv01"

    b = sdnes.Machine()
    b.load_state(blob)
    assert b.peek(0x7E1000) == 0x42
    assert b.clock() == a.clock()
    assert b.save_state() == blob  # byte-for-byte determinism


def test_bad_magic_is_rejected():
    m = sdnes.Machine()
    with pytest.raises(ValueError):
        m.load_state(b"NOTASTATE" + bytes(100))


def test_truncated_state_is_rejected():
    blob = sdnes.Machine().save_state()
    with pytest.raises(ValueError):
        sdnes.Machine().load_state(blob[:-10])


def test_rom_size_mismatch_is_rejected():
    blob = sdnes.Machine(make_rom(0x10000)).save_state()
    with pytest.raises(ValueError):
        sdnes.Machine().load_state(blob)