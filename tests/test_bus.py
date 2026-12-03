"""Bus mapping, mirrors, ROM windows, open bus, and clock costs, via the bindings."""
import sdnes


def make_rom(size: int, header: bytes = b"") -> bytes:
    """ROM whose byte at index i is (i >> 8), so each 256-byte page is recognizable."""
    body = bytes((i >> 8) & 0xFF for i in range(size))
    return header + body


def test_wram_mirrors_in_banks_00_and_80():
    m = sdnes.Machine()
    m.write(0x000123, 0x5A)
    assert m.peek(0x800123) == 0x5A
    assert m.peek(0x7E0123) == 0x5A


def test_full_wram_reaches_last_byte():
    m = sdnes.Machine()
    m.write(0x7FFFFF, 0xC3)
    assert m.peek(0x7FFFFF) == 0xC3
    assert m.peek(0x7E0000) == 0


def test_io_range_is_not_wram():
    m = sdnes.Machine()
    m.write(0x002000, 0x77)
    assert m.peek(0x7E2000) == 0


def test_lorom_banks_select_32k_pages():
    m = sdnes.Machine(make_rom(0x10000))
    assert m.peek(0x008000) == 0x00
    assert m.peek(0x018000) == 0x80
    assert m.peek(0x808000) == 0x00
    assert m.peek(0x818000) == 0x80


def test_small_rom_mirrors_past_its_end():
    m = sdnes.Machine(make_rom(0x10000))
    assert m.peek(0x038000) == 0x80  # bank $03 wraps onto the second page


def test_copier_header_is_stripped():
    rom = make_rom(0x8000, header=b"\xEE" * 512)
    m = sdnes.Machine(rom)
    assert m.rom_size() == 0x8000
    assert m.peek(0x008000) == 0x00  # without stripping this would read 0xEE


def test_rom_writes_are_ignored():
    m = sdnes.Machine(make_rom(0x10000))
    before = m.peek(0x008100)
    m.write(0x008100, before ^ 0xFF)
    assert m.peek(0x008100) == before


def test_unmapped_reads_return_last_bus_value():
    m = sdnes.Machine(make_rom(0x10000))
    last = m.read(0x008100)  # reads ROM index $100, which holds 0x01
    assert m.read(0x002100) == last


def test_cpu_reads_cost_master_cycles_by_region():
    m = sdnes.Machine()
    cases = [
        (0x000000, 8),  # WRAM mirror
        (0x002100, 6),  # PPU registers
        (0x002180, 6),  # WRAM data port: also in $2000-$3FFF
        (0x004016, 12),  # joypad serial
        (0x004210, 6),  # CPU registers
        (0x006000, 8),  # expansion
    ]
    for addr, expected in cases:
        start = m.clock()
        m.read(addr)
        assert m.clock() - start == expected, f"address {addr:#08x}"