"""PPU registers and video memory, reached through the CPU bus and DMA (milestone 7b)."""

from sdnes import Machine

# 32 KB ROM. Bank $00 offset $8000 maps to ROM[0].
ROM = bytes((i * 7 + 3) & 0xFF for i in range(0x8000))

VMAIN = 0x002115
VMADDL = 0x002116
VMADDH = 0x002117
VMDATAL = 0x002118
VMDATAH = 0x002119
CGADD = 0x002121
DMA0_CTRL = 0x004300    # DMAP0
DMA0_BBAD = 0x004301    # BBAD0: low byte of the $21xx B-bus address
DMA0_SRC = 0x004302     # A1T0 low, A1T0 high, A1B0 (bank)
DMA0_COUNT = 0x004305   # DAS0 low, DAS0 high
MDMAEN = 0x00420B


def start_dma(m, mode, b_reg, src, count):
    """Channel 0, A-bus to B-bus, with the given transfer mode and B-bus register."""
    m.write(DMA0_CTRL, mode)
    m.write(DMA0_BBAD, b_reg)
    m.write(DMA0_SRC, src & 0xFF)
    m.write(DMA0_SRC + 1, (src >> 8) & 0xFF)
    m.write(DMA0_SRC + 2, (src >> 16) & 0xFF)
    m.write(DMA0_COUNT, count & 0xFF)
    m.write(DMA0_COUNT + 1, (count >> 8) & 0xFF)
    m.write(MDMAEN, 0x01)


def test_cpu_writes_vram_through_the_bus():
    m = Machine(ROM)
    m.write(VMAIN, 0x80)
    m.write(VMADDL, 0x10)
    m.write(VMADDH, 0x00)
    m.write(VMDATAL, 0xAB)
    m.write(VMDATAH, 0xCD)
    assert m.vram()[0x20:0x22] == bytes([0xAB, 0xCD])


def test_dma_fills_vram_in_mode_1():
    m = Machine(ROM)
    m.write(VMAIN, 0x80)
    m.write(VMADDL, 0x00)
    m.write(VMADDH, 0x00)
    start_dma(m, mode=0x01, b_reg=0x18, src=0x8000, count=8)
    assert m.vram()[:8] == ROM[:8]


def test_dma_fills_cgram_in_mode_0():
    m = Machine(ROM)
    m.write(CGADD, 0x00)
    start_dma(m, mode=0x00, b_reg=0x22, src=0x8000, count=4)
    # The high byte of each colour keeps only bits 0-6.
    expected = bytes([ROM[0], ROM[1] & 0x7F, ROM[2], ROM[3] & 0x7F])
    assert m.cgram()[:4] == expected


def test_dma_fills_oam_in_mode_0():
    m = Machine(ROM)
    start_dma(m, mode=0x00, b_reg=0x04, src=0x8000, count=4)
    assert m.oam()[:4] == ROM[:4]


def test_ppu_state_survives_save_state():
    m = Machine(ROM)
    m.write(VMAIN, 0x80)
    m.write(VMADDL, 0x00)
    m.write(VMADDH, 0x00)
    start_dma(m, mode=0x01, b_reg=0x18, src=0x8000, count=8)
    blob = m.save_state()

    m2 = Machine(ROM)
    m2.load_state(blob)
    assert m2.vram()[:8] == ROM[:8]
    assert m2.save_state() == blob