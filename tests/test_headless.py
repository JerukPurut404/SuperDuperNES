"""Headless frame loop: whole frames through run_until, no display or audio."""

import pytest

from sdnes import Machine
from frontend.headless import FRAME_CLOCKS, HeadlessRunner


def make_rom(first_opcode: int = 0xEA) -> bytes:
    rom = bytearray(b"\xEA") * 0x8000  # NOPs everywhere
    rom[0] = first_opcode  # ROM offset 0 is $00:8000, where reset starts
    # JMP $8000 at $FFF9. Without it, the PC runs off the end of the bank after
    # about 32k NOPs and reaches $FFFC, which holds the reset vector bytes
    # ($00 = BRK). That would make the frames depend on code we did not intend.
    rom[0x7FF9:0x7FFC] = b"\x4C\x00\x80"
    rom[0x7FFC] = 0x00  # reset vector -> $8000
    rom[0x7FFD] = 0x80
    return bytes(rom)


def make_machine(first_opcode: int = 0xEA) -> Machine:
    m = Machine()
    m.load_rom(make_rom(first_opcode))
    return m


def test_frame_targets_are_absolute():
    m = make_machine()
    runner = HeadlessRunner(m)
    start = runner.target
    runner.run_frames(10)
    assert runner.target == start + 10 * FRAME_CLOCKS
    # The clock lands at or just past the last target, never far beyond it.
    assert 0 <= m.clock() - runner.target < 100  # ASSUMPTION: NOP overshoot bound


def test_one_frame_consumes_one_frame_of_clock():
    runner = HeadlessRunner(make_machine())
    cycles = runner.run_frame()
    assert FRAME_CLOCKS <= cycles < FRAME_CLOCKS + 100


def test_unimplemented_opcode_stops_the_frame_and_keeps_the_target():
    m = make_machine(first_opcode=0x42)  # WDM, not implemented yet
    runner = HeadlessRunner(m)
    before = runner.target
    with pytest.raises(NotImplementedError, match="42"):
        runner.run_frame()
    assert runner.target == before


def test_negative_frame_count_is_rejected():
    runner = HeadlessRunner(make_machine())
    with pytest.raises(ValueError):
        runner.run_frames(-1)