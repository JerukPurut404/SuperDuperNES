"""MVN through the bindings: a short program run to completion.

Uses a synthetic 32 KB LoROM built in this file, so no ROM is needed.
Needs the extension; fails loudly if it is missing.
"""

import sdnes

PROGRAM = bytes([
    0x18, 0xFB,         # CLC, XCE: native mode
    0xC2, 0x30,         # REP #$30: 16-bit A, X, Y
    0xA9, 0x00, 0x00,   # LDA #$0000: C = 0, so one byte moves
    0xA2, 0x00, 0x10,   # LDX #$1000
    0xA0, 0x00, 0x20,   # LDY #$2000
    0x54, 0x7E, 0x7E,   # MVN $7E,$7E
    0x80, 0xFE,         # spin
])


def program_rom() -> bytes:
    rom = bytearray(0x8000)
    rom[0 : len(PROGRAM)] = PROGRAM
    rom[0x7FC0:0x7FD5] = b"MVN TEST".ljust(21)
    rom[0x7FD5] = 0x20  # LoROM, slow
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])  # reset vector -> $8000
    return bytes(rom)


def test_mvn_copies_one_byte_through_the_bindings():
    m = sdnes.Machine(program_rom())
    m.write(0x7E1000, 0x5A)
    for _ in range(7):
        m.step()
    state = m.cpu_state()
    assert m.peek(0x7E2000) == 0x5A
    assert state["pc"] == 0x8010
    assert state["db"] == 0x7E
