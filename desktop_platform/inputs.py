"""SNES joypad bits, in the same layout as the hardware auto-joypad registers.

$4219 (JOY1H) is the high byte and $4218 (JOY1L) the low byte, so the 16-bit
value (high << 8) | low uses the bit positions below.
"""

from collections.abc import Callable


class Button:
    B = 1 << 15
    Y = 1 << 14
    SELECT = 1 << 13
    START = 1 << 12
    UP = 1 << 11
    DOWN = 1 << 10
    LEFT = 1 << 9
    RIGHT = 1 << 8
    A = 1 << 7
    X = 1 << 6
    L = 1 << 5
    R = 1 << 4


# Button names and their pad bits. The frontend maps each name to an SDL key,
# so this module does not need SDL.
KEY_BUTTONS: tuple[tuple[str, int], ...] = (
    ("UP", Button.UP),
    ("DOWN", Button.DOWN),
    ("LEFT", Button.LEFT),
    ("RIGHT", Button.RIGHT),
    ("B", Button.B),
    ("A", Button.A),
    ("Y", Button.Y),
    ("X", Button.X),
    ("L", Button.L),
    ("R", Button.R),
    ("START", Button.START),
    ("SELECT", Button.SELECT),
)


def pad_bits(is_down: Callable[[str], bool]) -> int:
    """The 16-bit pad value for the buttons whose names report as held."""
    bits = 0
    for name, bit in KEY_BUTTONS:
        if is_down(name):
            bits |= bit
    return bits
