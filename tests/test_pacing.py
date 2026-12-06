"""Pacing decisions in the app loop. Needs the frontend dependencies; fails loudly if missing."""
from frontend.app import AUDIO_TARGET_BYTES, audio_is_full
from frontend.audio import BYTES_PER_FRAME, SAMPLE_RATE


def test_target_is_60_ms_of_stereo_16_bit_sound():
    assert AUDIO_TARGET_BYTES == SAMPLE_RATE * BYTES_PER_FRAME * 60 // 1000
    assert AUDIO_TARGET_BYTES == 7680


def test_empty_queue_is_not_full():
    assert audio_is_full(0) is False


def test_one_byte_under_target_is_not_full():
    assert audio_is_full(AUDIO_TARGET_BYTES - 1) is False


def test_at_target_the_loop_waits():
    assert audio_is_full(AUDIO_TARGET_BYTES) is True


def test_target_argument_overrides_the_default():
    assert audio_is_full(100, target_bytes=100) is True
