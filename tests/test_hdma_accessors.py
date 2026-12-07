"""HDMA mask accessors: read-only views of the $420C state. No ROM needed."""
import sdnes


def test_hdma_enable_reads_back_the_written_mask():
    m = sdnes.Machine()
    m.write(0x420C, 0x80)
    assert m.hdma_enable() == 0x80
