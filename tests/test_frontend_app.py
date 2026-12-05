"""Frame loop through the real core, with the dummy SDL drivers.

The core is driven by a synthetic 32 KB LoROM built in this file, so the suite
needs no ROM. Needs pysdl2 and the extension; fails loudly if either is missing.
"""

import os

os.environ.setdefault("SDL_VIDEODRIVER", "dummy")
os.environ.setdefault("SDL_AUDIODRIVER", "dummy")

import pytest

import sdnes
from frontend import app
from frontend.headless import FRAME_CLOCKS

SPIN = bytes([0x80, 0xFE])  # BRA -2: spin at $00:8000 forever
WDM = bytes([0x42, 0x00])  # WDM ($42) is not implemented yet
OVERSHOOT_BOUND = 100  # ASSUMPTION: same bound as tests/test_headless.py


def synthetic_rom(program: bytes) -> bytes:
    """32 KB LoROM: `program` at $00:8000, reset vector to $8000, a minimal header."""
    rom = bytearray(0x8000)
    rom[0 : len(program)] = program
    rom[0x7FC0:0x7FD5] = b"SDNES SMOKE TEST".ljust(21)
    rom[0x7FD5] = 0x20  # map mode: LoROM, slow
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])  # reset vector -> $8000
    return bytes(rom)


def test_frames_run_and_the_clock_advances_by_whole_frames():
    machine = sdnes.Machine(synthetic_rom(SPIN))
    start = machine.clock()
    assert app.run_session(machine, frames=3, audio_enabled=False) == 3
    elapsed = machine.clock() - start
    assert 3 * FRAME_CLOCKS <= elapsed < 3 * FRAME_CLOCKS + OVERSHOOT_BOUND


def test_zero_frames_runs_nothing():
    machine = sdnes.Machine(synthetic_rom(SPIN))
    assert app.run_session(machine, frames=0, audio_enabled=False) == 0


def test_audio_is_drained_every_frame_even_without_a_device():
    machine = sdnes.Machine(synthetic_rom(SPIN))
    app.run_session(machine, frames=2, audio_enabled=False)
    assert machine.get_audio() == b""


def test_session_with_an_audio_device_runs():
    machine = sdnes.Machine(synthetic_rom(SPIN))
    assert app.run_session(machine, frames=2, audio_enabled=True) == 2


def test_unimplemented_opcode_stops_the_session_with_an_error():
    machine = sdnes.Machine(synthetic_rom(WDM))
    with pytest.raises(NotImplementedError):
        app.run_session(machine, frames=1, audio_enabled=False)
