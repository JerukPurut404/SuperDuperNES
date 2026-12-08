"""The keyboard-to-pad mapping, without SDL."""

from desktop_platform.inputs import KEY_BUTTONS, Button, pad_bits


def test_no_keys_held_gives_zero():
    assert pad_bits(lambda name: False) == 0


def test_each_name_sets_only_its_own_bit():
    for name, bit in KEY_BUTTONS:
        assert pad_bits(lambda held, n=name: held == n) == bit


def test_button_bits_are_distinct_and_fit_sixteen_bits():
    bits = [bit for _, bit in KEY_BUTTONS]
    assert len(set(bits)) == len(bits) == 12
    assert all(0 < bit < 1 << 16 for bit in bits)


def test_several_names_combine():
    held = {"UP", "A", "START"}
    assert pad_bits(lambda name: name in held) == Button.UP | Button.A | Button.START
