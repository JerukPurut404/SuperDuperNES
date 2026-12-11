"""Milestone 6b: HDMA, seen through the bindings."""

import numpy as np

from sdnes import Machine

FB_ROWS = 224
FRAME_CLOCKS = 262 * 1364
TABLE = 0x7E_1000  # table in WRAM, bank $7E


def make_rom() -> bytes:
    """32 KB of NOPs. A JMP at $FFF9 loops back to $8000."""
    rom = bytearray([0xEA]) * 0x8000
    rom[0x7FF9:0x7FFC] = bytes([0x4C, 0x00, 0x80])  # JMP $8000
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])  # reset vector -> $8000
    return bytes(rom)


def screen(m: Machine) -> np.ndarray:
    """The last frame as 224 rows of 256 BGR555 words."""
    return np.frombuffer(m.get_framebuffer(), dtype="<u2").reshape(224, 512)[:, ::2]


def run_frames(m: Machine, count: int) -> None:
    for _ in range(count):
        m.run_until(m.clock() + FRAME_CLOCKS)


def setup_gradient(m: Machine) -> None:
    """A white backdrop, and an HDMA table that sets brightness per line.

    Each line is one header byte (0x01: one line) and one brightness byte.
    The brightness rises from 0 at the top to 15 at the bottom.
    """
    # Backdrop: CGRAM colour 0 = white ($7FFF), so red shows the brightness.
    m.write(0x2121, 0)
    m.write(0x2122, 0xFF)
    m.write(0x2122, 0x7F)

    table = []
    for line in range(FB_ROWS):
        table += [0x01, line * 15 // (FB_ROWS - 1)]
    table.append(0x00)  # terminator, reached only if the table runs past line 223
    for i, byte in enumerate(table):
        m.write(TABLE + i, byte)

    # Channel 0: mode 0, one byte per line, to $2100 (INIDISP), table at $7E:1000.
    m.write(0x004300, 0x00)  # DMAP0: mode 0, A to B
    m.write(0x004301, 0x00)  # BBAD0: $2100
    m.write(0x004302, 0x00)  # A1T0 low
    m.write(0x004303, 0x10)  # A1T0 high: $1000
    m.write(0x004304, 0x7E)  # A1B0: bank $7E
    m.write(0x00420C, 0x01)  # HDMAEN: channel 0


def test_gradient_brightness_rises_down_the_screen():
    m = Machine(make_rom())
    setup_gradient(m)  # set up before start_video, so line 0 sees it
    m.start_video()
    run_frames(m, 2)  # the first line 0 may come late; two frames cover it
    reds = (screen(m)[:, 0] & 0x1F).astype(int)
    assert reds[0] == 0
    assert reds[-1] == 31
    assert (np.diff(reds) >= 0).all()


def test_table_restarts_every_frame():
    m = Machine(make_rom())
    setup_gradient(m)
    m.start_video()
    run_frames(m, 2)
    first = screen(m).copy()
    # The table ends at line 224, which is never run, so the pointer sits on the
    # terminator at the end of each frame. Only a restart at line 0 brings the
    # gradient back.
    run_frames(m, 1)
    assert (screen(m) == first).all()