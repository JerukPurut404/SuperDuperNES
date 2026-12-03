"""Cartridge SRAM through the bindings. The SRAM size comes from the LoROM header."""

import pytest

from sdnes import Machine

HDR = 0x7FC0


def make_rom(sram_code=0x03):
    rom = bytearray(0x8000)
    rom[HDR + 0x15] = 0x20  # LoROM, slow
    rom[HDR + 0x17] = 0x05  # 32 KB ROM
    rom[HDR + 0x18] = sram_code
    checksum = 0x1234
    rom[HDR + 0x1C : HDR + 0x1E] = (checksum ^ 0xFFFF).to_bytes(2, "little")
    rom[HDR + 0x1E : HDR + 0x20] = checksum.to_bytes(2, "little")
    rom[0x7FFC:0x7FFE] = (0x8000).to_bytes(2, "little")
    return bytes(rom)


def test_sram_is_sized_by_header_and_starts_zeroed():
    m = Machine(make_rom(0x03))
    assert len(m.sram()) == 8 * 1024
    assert m.sram() == bytes(8 * 1024)


def test_sram_write_then_read_through_the_bus():
    m = Machine(make_rom(0x03))
    m.write(0x70_0010, 0x5A)
    assert m.read(0x70_0010) == 0x5A
    assert m.peek(0xF0_0010) == 0x5A  # F0 mirrors 70


def test_sram_round_trips_through_save_state():
    m = Machine(make_rom(0x03))
    m.write(0x70_0100, 0x7A)
    state = m.save_state()
    m2 = Machine(make_rom(0x03))
    m2.load_state(state)
    assert m2.peek(0x70_0100) == 0x7A


def test_load_sram_restores_a_saved_file():
    data = bytes(range(256)) * 32  # 8 KB
    m = Machine(make_rom(0x03))
    m.load_sram(data)
    assert m.sram() == data
    assert m.read(0x70_0001) == 1


def test_wrong_size_sram_is_rejected():
    m = Machine(make_rom(0x03))
    with pytest.raises(ValueError, match="SRAM is 8192 bytes"):
        m.load_sram(b"\x00" * 100)


def test_no_sram_when_header_says_none():
    m = Machine(make_rom(0x00))
    assert m.sram() == b""
    assert m.peek(0x70_0010) == 0