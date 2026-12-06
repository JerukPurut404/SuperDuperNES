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
