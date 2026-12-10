"""Read-only PPU register view through the bindings. Needs the extension."""
import sdnes


def test_registers_report_what_was_written():
    m = sdnes.Machine()
    m.write(0x2100, 0x0F)
    m.write(0x2105, 0x01)
    m.write(0x212C, 0x11)
    m.write(0x2131, 0x20)
    m.write(0x2132, 0xE8)
    regs = m.ppu_registers()
    assert regs["INIDISP"] == 0x0F
    assert regs["BGMODE"] == 0x01
    assert regs["TM"] == 0x11
    assert regs["CGADSUB"] == 0x20
    assert regs["COLDATA"] == 0xE8
    assert regs["scroll"] == [0] * 8


def test_window_mask_registers_are_reported():
    m = sdnes.Machine()
    m.write(0x2123, 0x22)
    m.write(0x2124, 0x03)
    m.write(0x212A, 0x04)
    m.write(0x212E, 0x15)
    m.write(0x212F, 0x02)
    regs = m.ppu_registers()
    assert regs["W12SEL"] == 0x22
    assert regs["W34SEL"] == 0x03
    assert regs["WBGLOG"] == 0x04
    assert regs["TMW"] == 0x15
    assert regs["TSW"] == 0x02
