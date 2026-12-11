"""Milestone 7c: background rendering, seen through the bindings."""

import numpy as np

from sdnes import Machine

FB_BYTES = 512 * 224 * 2
LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS  # 357,368 master clocks
VBLANK_LINE = 225


def make_rom() -> bytes:
    """32 KB of NOPs. A JMP at $FFF9 loops back to $8000."""
    rom = bytearray([0xEA]) * 0x8000
    rom[0x7FF9:0x7FFC] = bytes([0x4C, 0x00, 0x80])  # JMP $8000
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])  # reset vector -> $8000
    return bytes(rom)


def run_frame(m: Machine) -> None:
    m.run_until(m.clock() + FRAME_CLOCKS)


def screen(m: Machine) -> np.ndarray:
    """The last frame as 224 rows of 256 BGR555 words."""
    return np.frombuffer(m.get_framebuffer(), dtype="<u2").reshape(224, 512)[:, ::2]


def set_backdrop_red(m: Machine) -> None:
    m.write(0x2121, 0)  # CGADD: colour 0, the backdrop
    m.write(0x2122, 0x1F)  # low byte: red 31
    m.write(0x2122, 0x00)  # high byte: green 0, blue 0


def test_framebuffer_is_512_by_224_bgr555_words():
    m = Machine(make_rom())
    assert len(m.get_framebuffer()) == FB_BYTES


def test_backdrop_colour_fills_every_visible_line():
    m = Machine(make_rom())
    m.start_video()
    set_backdrop_red(m)
    m.write(0x2100, 0x0F)  # screen on, full brightness
    run_frame(m)
    assert (screen(m) == 0x001F).all()


def test_forced_blank_blanks_the_next_frame():
    m = Machine(make_rom())
    m.start_video()
    set_backdrop_red(m)
    m.write(0x2100, 0x0F)
    run_frame(m)
    assert (screen(m) == 0x001F).all()
    m.write(0x2100, 0x80)  # forced blank
    run_frame(m)
    assert (screen(m) == 0).all()


def test_bg1_tile_from_vram_reaches_the_framebuffer():
    m = Machine(make_rom())
    m.start_video()
    m.write(0x2105, 0x01)  # BGMODE: mode 1
    m.write(0x2115, 0x80)  # VMAIN: step after the high byte
    m.write(0x2116, 0x00)  # VRAM word $1000, which is byte $2000
    m.write(0x2117, 0x10)
    for _ in range(8):  # tile 0, plane 0 all ones: colour index 1 everywhere
        m.write(0x2118, 0xFF)
        m.write(0x2119, 0x00)
    m.write(0x212C, 0x01)  # TM: BG1 on the main screen (spec correction, see RUST-NOTES)
    m.write(0x2107, 0x00)  # BG1 map at VRAM byte 0, 32 x 32 tiles
    m.write(0x210B, 0x01)  # BG1 characters at nibble 1, byte $2000
    m.write(0x2121, 1)  # CGRAM colour 1: pure red
    m.write(0x2122, 0x1F)
    m.write(0x2122, 0x00)
    m.write(0x2100, 0x0F)  # screen on
    run_frame(m)
    assert (screen(m) == 0x001F).all()


def test_vram_writes_are_refused_while_the_screen_is_drawing():
    m = Machine(make_rom())
    m.start_video()
    m.write(0x2100, 0x0F)  # screen on, so the gate applies
    run_frame(m)
    m.idle(10 * LINE_CLOCKS)  # now on visible line 10
    m.write(0x2116, 0x00)
    m.write(0x2117, 0x00)
    m.write(0x2118, 0xAA)
    assert m.vram()[0] == 0  # refused: line 10 is being drawn
    m.idle((VBLANK_LINE - 10) * LINE_CLOCKS)  # on to line 225: V-blank
    m.write(0x2116, 0x00)
    m.write(0x2117, 0x00)
    m.write(0x2118, 0xAA)
    assert m.vram()[0] == 0xAA

def full_screen(m: Machine) -> np.ndarray:
    """The last frame as 224 rows of 512 output columns."""
    return np.frombuffer(m.get_framebuffer(), dtype="<u2").reshape(224, 512)



def test_256_wide_pixels_are_doubled_in_the_output():
    m = Machine(make_rom())
    m.start_video()
    set_backdrop_red(m)
    m.write(0x2100, 0x0F)
    run_frame(m)
    full = full_screen(m)
    assert (full[:, 0::2] == full[:, 1::2]).all()
    assert (full == 0x001F).all()



def test_fb_size_is_512_by_224():
    assert Machine().fb_size() == (512, 224)
