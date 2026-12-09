"""Second serial pad: empty by default, and reads its word once connected."""

import sdnes


def strobe(machine):
    machine.write(0x4016, 1)
    machine.write(0x4016, 0)


def test_empty_pad_two_reads_zero_forever():
    machine = sdnes.Machine()
    machine.set_buttons(1, 0xFFF0)
    strobe(machine)
    bits = [machine.read(0x4017) & 1 for _ in range(20)]
    assert bits == [0] * 20


def test_connected_pad_two_reads_its_word_then_ones():
    machine = sdnes.Machine()
    machine.set_pad_connected(1, True)
    machine.set_buttons(1, 0x4000)  # Y
    strobe(machine)
    bits = [machine.read(0x4017) & 1 for _ in range(18)]
    # B (clear), Y (set), 14 clear bits, then the line reads 1.
    assert bits == [0, 1] + [0] * 14 + [1, 1]
