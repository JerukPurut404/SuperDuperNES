"""Colour math through the bindings: with the title-screen register values, the
fixed colour appears only inside the math window (window 1 inside, $23). Needs
the extension; fails loudly if it is missing."""

import numpy as np

from sdnes import Machine

LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS


def make_rom() -> bytes:
    """32 KB of NOPs. A JMP at $FFF9 loops back to $8000."""
    rom = bytearray([0xEA]) * 0x8000
    rom[0x7FF9:0x7FFC] = bytes([0x4C, 0x00, 0x80])
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])
    return bytes(rom)


def screen(m: Machine) -> np.ndarray:
    return np.frombuffer(m.get_framebuffer(), dtype="<u2").reshape(224, 512)[:, ::2]


def test_fixed_colour_shows_only_inside_the_window():
    m = Machine(make_rom())
    m.start_video()
    m.write(0x2100, 0x0F)  # INIDISP: screen on, full brightness
    m.write(0x2105, 0x01)  # BGMODE: mode 1
    m.write(0x2132, 0x33)  # COLDATA: red 19
    m.write(0x2131, 0x20)  # CGADSUB: colour math on the backdrop
    m.write(0x2130, 0x12)  # CGWSEL: math only inside the math window
    m.write(0x2125, 0x23)  # WOBJSEL: window 1 inside, for math
    m.write(0x2126, 62)  # WH0
    m.write(0x2127, 194)  # WH1
    m.run_until(m.clock() + FRAME_CLOCKS)
    row = screen(m)[0]
    assert row[10] == 0
    assert row[250] == 0
    assert row[128] == 19
