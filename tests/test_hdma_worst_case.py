"""Worst-case HDMA frame: eight indirect channels, four bytes each, on every line.

Each channel reads, per line, a header, a 16-bit indirect pointer and four data
bytes: 8 * 64 = 512 clocks per H-blank, the worst case the cost model allows.
Channel 7 drives INIDISP ($2100) and alternates full brightness and black on
consecutive lines, so a line that shows a neighbour's value fails. Channels 0-6
write write-only registers ($2130-$2133) and only add load.

Proves: every visible line shows the value its own table entry gave, on two
frames, and the second frame reads new data through the same table.

Cannot prove from Python: that the burst overlaps the next line's start. The
clock inside a burst is not visible here. The Rust regression test
hdma_time_is_not_lost_when_it_outruns_an_enclosing_idle covers the clock.

ASSUMPTION: line N of frame F starts at clock F * FRAME_CLOCKS + N * LINE_CLOCKS.
tests/test_hdma.py relies on the same alignment.
"""

import numpy as np
from sdnes import Machine

LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS
VISIBLE_LINES = 224
PROBE_LINE = 230  # V-blank: lines 0-223 are drawn, nothing of the next frame yet
CHANNELS = 8
BLOCK = 4  # mode 4 writes four registers, so four data bytes per line
ENTRY = 3  # one-line block: header byte plus 16-bit pointer
STRIDE = 0x400  # 673-byte tables and 896-byte data fit in 1 KB each
TABLE_BASE = 0x1000  # WRAM offsets in bank $7E
DATA_BASE = 0x8000
WRAM = 0x7E0000

INIDISP = 0x2100
CGADD = 0x2121
CGDATA = 0x2122
HDMAEN = 0x420C
MODE_INDIRECT_4 = 0x44  # bit 6 indirect, bits 2-0 mode 4


def make_rom() -> bytes:
    rom = bytearray(b"\xEA" * 0x8000)  # NOP fill
    rom[0x7FF9:0x7FFC] = bytes([0x4C, 0x00, 0x80])  # JMP $8000 loop
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])  # reset vector -> $8000
    return bytes(rom)


def brightness_for(line: int, bright_on_even: bool) -> int:
    lit = (line % 2 == 0) == bright_on_even
    return 15 if lit else 0


def write_brightness(m: Machine, bright_on_even: bool) -> None:
    base = DATA_BASE + (CHANNELS - 1) * STRIDE
    for line in range(VISIBLE_LINES):
        m.write(WRAM + base + BLOCK * line, brightness_for(line, bright_on_even))


def load_tables(m: Machine, bright_on_even: bool) -> None:
    for k in range(CHANNELS):
        table = TABLE_BASE + k * STRIDE
        data = DATA_BASE + k * STRIDE
        for line in range(VISIBLE_LINES):
            entry = WRAM + table + ENTRY * line
            pointer = data + BLOCK * line
            m.write(entry, 0x01)  # one line, not repeat
            m.write(entry + 1, pointer & 0xFF)
            m.write(entry + 2, pointer >> 8)
        m.write(WRAM + table + ENTRY * VISIBLE_LINES, 0x00)  # terminator
    # Channels 0-6 keep their data at zero (WRAM starts zeroed).
    write_brightness(m, bright_on_even)


def program_channels(m: Machine) -> None:
    for k in range(CHANNELS):
        reg = 0x4300 + 0x10 * k
        table = TABLE_BASE + k * STRIDE
        m.write(reg, MODE_INDIRECT_4)
        m.write(reg + 1, 0x00 if k == CHANNELS - 1 else 0x30)  # B-bus base
        m.write(reg + 2, table & 0xFF)
        m.write(reg + 3, table >> 8)
        m.write(reg + 4, 0x7E)  # table bank
        m.write(reg + 7, 0x7E)  # indirect data bank


def set_backdrop_white(m: Machine) -> None:
    m.write(CGADD, 0)
    m.write(CGDATA, 0xFF)
    m.write(CGDATA, 0x7F)


def frame_line_clock(frame: int, line: int) -> int:
    return frame * FRAME_CLOCKS + line * LINE_CLOCKS


def screen(m: Machine) -> np.ndarray:
    return np.frombuffer(m.get_framebuffer(), dtype="<u2").reshape(VISIBLE_LINES, 512)[:, ::2]


def assert_frame(m: Machine, bright_on_even: bool) -> None:
    expected = np.array(
        [0x7FFF if brightness_for(y, bright_on_even) else 0 for y in range(VISIBLE_LINES)],
        dtype=np.uint16,
    )
    bad = np.nonzero(np.any(screen(m) != expected[:, None], axis=1))[0]
    assert bad.size == 0, f"screen lines disagree with their HDMA data; first bad line {bad[0]}"


def test_eight_indirect_channels_every_line_reaches_the_screen():
    m = Machine(make_rom())
    set_backdrop_white(m)
    load_tables(m, bright_on_even=True)
    program_channels(m)
    m.write(HDMAEN, 0xFF)
    m.start_video()

    first = m.clock() // FRAME_CLOCKS + 1
    m.run_until(frame_line_clock(first, PROBE_LINE))
    assert_frame(m, bright_on_even=True)

    # Still in V-blank: 224 writes cost about 1.8k clocks, far short of line 0.
    write_brightness(m, bright_on_even=False)
    m.run_until(frame_line_clock(first + 1, PROBE_LINE))
    assert_frame(m, bright_on_even=False)
