"""LoROM header parsing through the bindings."""

from sdnes import Machine

HDR = 0x7FC0


def make_rom(title=b"TEST ROM", map_mode=0x20, sram_code=0x03, checksum_ok=True):
    rom = bytearray(0x8000)
    rom[HDR : HDR + 21] = title.ljust(21, b" ")
    rom[HDR + 0x15] = map_mode
    rom[HDR + 0x16] = 0x02
    rom[HDR + 0x17] = 0x05  # 32 KB ROM
    rom[HDR + 0x18] = sram_code
    checksum = 0x1234
    complement = checksum ^ 0xFFFF
    if not checksum_ok:
        complement ^= 0x0001
    rom[HDR + 0x1C : HDR + 0x1E] = complement.to_bytes(2, "little")
    rom[HDR + 0x1E : HDR + 0x20] = checksum.to_bytes(2, "little")
    rom[0x7FFC:0x7FFE] = (0x8000).to_bytes(2, "little")
    return bytes(rom)


def test_rom_info_reads_the_header_fields():
    info = Machine(make_rom(map_mode=0x30, sram_code=0x03)).rom_info()
    assert info["title"] == "TEST ROM"
    assert info["map_mode"] == 0x30
    assert info["rom_size"] == 32 * 1024
    assert info["sram_size"] == 8 * 1024
    assert info["fast_rom"] is True
    assert info["reset_vector"] == 0x8000


def test_bad_checksum_gives_no_header():
    assert Machine(make_rom(checksum_ok=False)).rom_info() is None