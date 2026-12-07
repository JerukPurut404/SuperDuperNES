"""Multiply and divide unit through the bindings. No ROM needed."""
import sdnes


def test_multiply_reads_back_through_the_bus():
    m = sdnes.Machine()
    m.write(0x4202, 0x12)
    m.write(0x4203, 0x34)
    assert m.peek(0x4216) == 0xA8
    assert m.peek(0x4217) == 0x03


def test_divide_reads_back_through_the_bus():
    m = sdnes.Machine()
    m.write(0x4204, 0x00)
    m.write(0x4205, 0x01)
    m.write(0x4206, 0x33)
    assert m.peek(0x4214) == 0x05
    assert m.peek(0x4215) == 0x00
    assert m.peek(0x4216) == 0x01
    assert m.peek(0x4217) == 0x00
