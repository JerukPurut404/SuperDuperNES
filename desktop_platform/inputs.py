"""SNES joypad bits, in the same layout as the hardware auto-joypad registers.
$4219 (JOY1H) is the high byte and $4218 (JOY1L) the low byte, so the 16-bit
value (high << 8) | low uses the bit positions below.
"""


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
