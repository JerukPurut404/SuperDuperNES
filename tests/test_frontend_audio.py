"""Audio output through the dummy audio driver. Needs pysdl2, not the extension."""

import os

os.environ.setdefault("SDL_AUDIODRIVER", "dummy")

from frontend.audio import MAX_QUEUED_BYTES, AudioOut, admit


def test_cap_is_one_hundred_milliseconds_of_stereo_32k():
    assert MAX_QUEUED_BYTES == 12800


def test_admit_accepts_a_block_that_fits():
    assert admit(queued_bytes=0, incoming_bytes=2128)


def test_admit_accepts_exactly_the_limit():
    assert admit(queued_bytes=MAX_QUEUED_BYTES - 4, incoming_bytes=4)


def test_admit_rejects_any_byte_over_the_limit():
    assert not admit(queued_bytes=MAX_QUEUED_BYTES, incoming_bytes=1)


def test_device_opens_and_accepts_a_block_and_an_empty_one():
    audio = AudioOut()
    try:
        assert audio.queue(bytes(4 * 512))
        assert audio.queue(b"")
        assert audio.dropped_blocks == 0
    finally:
        audio.close()


def test_full_queue_drops_new_blocks_and_counts_them():
    audio = AudioOut()
    try:
        accepted = [audio.queue(bytes(4000)) for _ in range(100)]
        assert accepted[0] is True
        assert audio.dropped_blocks == accepted.count(False)
        assert audio.dropped_blocks >= 90
    finally:
        audio.close()
