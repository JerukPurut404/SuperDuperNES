"""Opcode-level tests through the bindings.

Each test builds a 32 KB LoROM image with code at $00:8000, the reset entry
point, then steps the CPU. Timing is checked only where the cycle count is
the point of the test.
"""

import pytest
import sdnes

ROM_SIZE = 32 * 1024
RESET_VECTOR_OFFSET = 0x7FFC  # $00:FFFC is ROM offset $7FFC in LoROM
ENTRY = 0x8000


def make_program(code: bytes) -> bytes:
    if len(code) > RESET_VECTOR_OFFSET:
        raise ValueError("test program overlaps the reset vector")
    rom = bytearray(ROM_SIZE)
    rom[: len(code)] = code
    rom[RESET_VECTOR_OFFSET] = ENTRY & 0xFF
    rom[RESET_VECTOR_OFFSET + 1] = ENTRY >> 8
    return bytes(rom)


def machine_with(code: bytes) -> sdnes.Machine:
    return sdnes.Machine(make_program(code))


def run(m: sdnes.Machine, count: int) -> None:
    for _ in range(count):
        m.step()


def test_reset_starts_at_entry_in_emulation_mode():
    s = machine_with(bytes([0xEA])).cpu_state()
    assert s["pc"] == ENTRY
    assert s["pb"] == 0
    assert s["e"] is True
    assert s["sp"] == 0x01FF


def test_lda_immediate_loads_a_and_costs_two_rom_fetches():
    m = machine_with(bytes([0xA9, 0x42]))  # LDA #$42
    cycles = m.step()
    s = m.cpu_state()
    assert s["a"] == 0x42
    assert s["pc"] == 0x8002
    assert cycles == 16  # two ROM fetches at 8 master cycles each


def test_sta_writes_wram_visible_through_peek():
    m = machine_with(bytes([0xA9, 0x5A, 0x8D, 0x00, 0x02]))  # LDA #$5A; STA $0200
    run(m, 2)
    assert m.peek(0x000200) == 0x5A


def test_countdown_loop_runs_to_zero():
    # LDX #3 / loop: DEX / BNE loop
    m = machine_with(bytes([0xA2, 0x03, 0xCA, 0xD0, 0xFD]))
    run(m, 7)  # one LDX, then three DEX/BNE pairs
    s = m.cpu_state()
    assert s["x"] == 0
    assert s["pc"] == 0x8005


def test_jsr_and_rts_return_to_the_next_instruction():
    code = bytes([
        0x20, 0x06, 0x80,  # $8000 JSR $8006
        0xA9, 0x11,        # $8003 LDA #$11
        0xEA,              # $8005 NOP (filler)
        0xA9, 0x22,        # $8006 subroutine: LDA #$22
        0x60,              # $8008 RTS
    ])
    m = machine_with(code)
    m.step()  # JSR
    s = m.cpu_state()
    assert s["pc"] == 0x8006
    assert s["sp"] == 0x01FD
    run(m, 3)  # LDA #$22, RTS, LDA #$11
    s = m.cpu_state()
    assert s["a"] == 0x11
    assert s["pc"] == 0x8005
    assert s["sp"] == 0x01FF


def test_pha_pla_round_trip_through_the_stack():
    m = machine_with(bytes([0xA9, 0x7F, 0x48, 0xA9, 0x00, 0x68]))
    run(m, 4)  # LDA #$7F, PHA, LDA #$00, PLA
    s = m.cpu_state()
    assert s["a"] == 0x7F
    assert s["sp"] == 0x01FF


def test_decimal_adc_adds_bcd():
    m = machine_with(bytes([0xF8, 0x18, 0xA9, 0x19, 0x69, 0x09]))
    run(m, 4)  # SED, CLC, LDA #$19, ADC #$09
    assert m.cpu_state()["a"] == 0x28


def test_unimplemented_opcode_raises_with_its_address():
    m = machine_with(bytes([0x02]))  # COP, not written yet
    with pytest.raises(NotImplementedError, match=r"\$02 at \$008000"):
        m.step()
    assert m.cpu_state()["pc"] == 0x8001


def test_save_state_mid_program_then_replay_matches():
    m = machine_with(bytes([0xA2, 0x03, 0xCA, 0xD0, 0xFD]))
    run(m, 3)
    snapshot = m.save_state()
    run(m, 4)
    expected = m.cpu_state()
    m.load_state(snapshot)
    run(m, 4)
    assert m.cpu_state() == expected