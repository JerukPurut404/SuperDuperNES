import sdnes

LINE = 1364
FRAME = 262 * LINE
VBLANK = 225 * LINE
HVBJOY = 0x004212


def make_nop_rom():
    """32 KB of NOPs with the reset vector pointing at $8000."""
    rom = bytearray(b"\xEA" * 0x8000)
    rom[0x7FFC] = 0x00  # reset vector low byte
    rom[0x7FFD] = 0x80  # reset vector high byte
    return bytes(rom)


def test_run_until_reaches_target_with_bounded_overshoot():
    m = sdnes.Machine()
    m.load_rom(make_nop_rom())
    start = m.clock()
    target = start + 10_000
    ran = m.run_until(target)
    assert m.clock() >= target
    assert m.clock() - target < 100  # at most one NOP past the target
    assert ran == m.clock() - start


def test_running_into_vblank_sets_hvbjoy():
    m = sdnes.Machine()
    m.load_rom(make_nop_rom())
    m.start_video()
    m.run_until(VBLANK + 10)
    assert m.peek(HVBJOY) & 0x80