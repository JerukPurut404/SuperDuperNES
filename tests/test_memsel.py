"""MEMSEL ($420D) gates FastROM timing for banks $80-$FF.

Needs both the header's FastROM bit (map mode bit 4) and MEMSEL bit 0.
Costs from bus/lorom.rs: 8 master cycles slow, 6 fast.
ASSUMPTION: a slow header ignores MEMSEL; banks $00-$7D stay slow.
"""

from sdnes import Machine

MEMSEL = 0x00420D
ROM_SIZE = 0x7FD7
MAP_MODE = 0x7FD5
CHECKSUM_COMPLEMENT = 0x7FDC
CHECKSUM = 0x7FDE
RESET = 0x7FFC


def make_rom(map_mode: int) -> bytes:
    rom = bytearray(b"\xEA") * 0x8000  # 32 KB of NOPs
    rom[MAP_MODE] = map_mode
    rom[ROM_SIZE] = 0x05  # 32 KB
    # Complement and checksum must pair up, or the header is rejected.
    rom[CHECKSUM_COMPLEMENT:CHECKSUM_COMPLEMENT + 2] = (0x0000).to_bytes(2, "little")
    rom[CHECKSUM:CHECKSUM + 2] = (0xFFFF).to_bytes(2, "little")
    rom[RESET:RESET + 2] = (0x8000).to_bytes(2, "little")
    return bytes(rom)


def read_cost(m, addr):
    before = m.clock()
    m.read(addr)
    return m.clock() - before


def test_fast_header_runs_fast_only_after_memsel():
    m = Machine()
    m.load_rom(make_rom(0x30))  # LoROM + FastROM
    assert read_cost(m, 0x808000) == 8
    m.write(MEMSEL, 0x01)  # write returns None; don't assert on it
    assert read_cost(m, 0x808000) == 6
    m.write(MEMSEL, 0x00)
    assert read_cost(m, 0x808000) == 8


def test_bank_00_stays_slow_even_with_memsel():
    m = Machine()
    m.load_rom(make_rom(0x30))
    m.write(MEMSEL, 0x01)
    assert read_cost(m, 0x008000) == 8


def test_slow_header_ignores_memsel():
    # Positive control first: the same write speeds up a fast header.
    fast = Machine()
    fast.load_rom(make_rom(0x30))
    fast.write(MEMSEL, 0x01)
    assert read_cost(fast, 0x808000) == 6

    slow = Machine()
    slow.load_rom(make_rom(0x20))  # LoROM, SlowROM
    slow.write(MEMSEL, 0x01)
    assert read_cost(slow, 0x808000) == 8