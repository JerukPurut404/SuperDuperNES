"""Pure conversions for the frontend. These need numpy, not the extension."""
import numpy as np
import pytest

from frontend.convert import FB_BYTES, expand_bgr555, planar_to_interleaved


def frame_of(word):
    """A framebuffer with every pixel set to one BGR555 word."""
    return (np.full(FB_BYTES // 2, word, dtype="<u2")).tobytes()


def pixel(rgba, x=0, y=0):
    return tuple(int(v) for v in rgba[y, x])


def test_white_expands_to_full_intensity():
    rgba = expand_bgr555(frame_of(0x7FFF))
    assert pixel(rgba) == (255, 255, 255, 255)


def test_black_expands_to_zero_with_opaque_alpha():
    rgba = expand_bgr555(frame_of(0x0000))
    assert pixel(rgba) == (0, 0, 0, 255)


def test_primaries_land_in_their_own_channel():
    assert pixel(expand_bgr555(frame_of(0x001F))) == (255, 0, 0, 255)  # red: bits 0-4
    assert pixel(expand_bgr555(frame_of(0x03E0))) == (0, 255, 0, 255)  # green: bits 5-9
    assert pixel(expand_bgr555(frame_of(0x7C00))) == (0, 0, 255, 255)  # blue: bits 10-14


def test_five_bit_levels_expand_by_bit_replication():
    # Red level 16 (binary 10000): (16 << 3) | (16 >> 2) = 128 | 4 = 132.
    assert pixel(expand_bgr555(frame_of(0x0010))) == (132, 0, 0, 255)


def test_shape_and_pixel_order_follow_the_framebuffer():
    # Word 0 is the top-left pixel; the first pixel of row 1 is word 512.
    words = np.zeros(FB_BYTES // 2, dtype="<u2")
    words[0] = 0x001F
    words[512] = 0x7C00
    rgba = expand_bgr555(words.tobytes())
    assert rgba.shape == (224, 512, 4)
    assert pixel(rgba, 0, 0) == (255, 0, 0, 255)
    assert pixel(rgba, 0, 1) == (0, 0, 255, 255)


def test_wrong_framebuffer_length_is_rejected():
    with pytest.raises(ValueError):
        expand_bgr555(bytes(FB_BYTES - 2))


def test_planar_audio_is_interleaved_left_then_right():
    # Frames: (L=1, R=3) and (L=2, R=4), planar as [1, 2, 3, 4].
    planar = np.array([1, 2, 3, 4], dtype="<i2").tobytes()
    out = planar_to_interleaved(planar)
    assert np.frombuffer(out, dtype="<i2").tolist() == [1, 3, 2, 4]


def test_empty_audio_gives_empty_output():
    assert planar_to_interleaved(b"") == b""


def test_partial_frame_is_rejected():
    with pytest.raises(ValueError):
        planar_to_interleaved(bytes(6))
