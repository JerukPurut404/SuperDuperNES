"""General-purpose DMA through the bindings.

ASSUMPTION: 8 master clocks of setup per channel and 8 per byte. The $420B
write itself costs 6 (system register region). See RUST-NOTES.md.
"""
import sdnes

ROM = bytes((i * 7 + 3) & 0xFF for i in range(0x8000))


def setup_channel0(m, count):
    # A-to-B, mode 0, B=$2180 (WMDATA), source $00:8000.
    m.write(0x4300, 0x00)
    m.write(0x4301, 0x80)
    m.write(0x4302, 0x00)
    m.write(0x4303, 0x80)
    m.write(0x4304, 0x00)
    m.write(0x4305, count & 0xFF)
    m.write(0x4306, count >> 8)


def test_dma_copies_rom_bytes_into_wram_through_the_port():
    m = sdnes.Machine()
    m.load_rom(ROM)
    setup_channel0(m, 4)
    m.write(0x420B, 0x01)
    assert [m.peek(0x7E0000 + i) for i in range(4)] == list(ROM[:4])


def test_dma_clock_cost_matches_the_model():
    m = sdnes.Machine()
    m.load_rom(ROM)
    setup_channel0(m, 4)
    before = m.clock()
    m.write(0x420B, 0x01)
    assert m.clock() - before == 6 + 8 + 4 * 8