"""Cartridge header parsing through the bindings: LoROM and HiROM images."""
from sdnes import Machine

LOROM_HDR = 0x7FC0
HIROM_HDR = 0xFFC0


def write_header(rom, base, title, map_mode, sram_code, checksum_ok=True, rom_code=0x05):
    rom[base : base + 21] = title.ljust(21, b" ")
    rom[base + 0x15] = map_mode
    rom[base + 0x16] = 0x02
    rom[base + 0x17] = rom_code
    rom[base + 0x18] = sram_code
    checksum = 0x1234
    complement = checksum ^ 0xFFFF
    if not checksum_ok:
        complement ^= 0x0001
    rom[base + 0x1C : base + 0x1E] = complement.to_bytes(2, "little")
    rom[base + 0x1E : base + 0x20] = checksum.to_bytes(2, "little")
    rom[base + 0x3C : base + 0x3E] = (0x8000).to_bytes(2, "little")


def make_rom(title=b"TEST ROM", map_mode=0x20, sram_code=0x03, checksum_ok=True):
    rom = bytearray(0x8000)
    write_header(rom, LOROM_HDR, title, map_mode, sram_code, checksum_ok)
    return bytes(rom)


def make_hirom_rom(map_mode=0x31):
    rom = bytearray(0x40000)  # 256 KB
    write_header(rom, HIROM_HDR, b"HIROM TEST", map_mode, 0x00, rom_code=0x08)
    return bytes(rom)


def test_rom_info_reads_the_header_fields():
    info = Machine(make_rom(map_mode=0x30, sram_code=0x03)).rom_info()
    assert info["title"] == "TEST ROM"
    assert info["map"] == "lorom"
    assert info["map_mode"] == 0x30
    assert info["rom_size"] == 32 * 1024
    assert info["sram_size"] == 8 * 1024
    assert info["fast_rom"] is True
    assert info["reset_vector"] == 0x8000
    assert info["checksum_ok"] is True


def test_bad_checksum_is_flagged_not_rejected():
    info = Machine(make_rom(checksum_ok=False)).rom_info()
    assert info is not None
    assert info["title"] == "TEST ROM"
    assert info["checksum_ok"] is False


def test_hirom_header_is_selected_at_ffc0():
    info = Machine(make_hirom_rom()).rom_info()
    assert info is not None
    assert info["map"] == "hirom"
    assert info["title"] == "HIROM TEST"
    assert info["map_mode"] == 0x31
    assert info["checksum_ok"] is True
    assert info["reset_vector"] == 0x8000
