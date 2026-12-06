"""Audio: one SDL2 queued-audio device fed with interleaved stereo int16 frames.

The core's planar blocks go through frontend.convert.planar_to_interleaved and
then into SDL's queue. The queue is capped at MAX_QUEUED_MS. A block that would
push the queue past the cap is dropped and counted, so latency cannot grow
without bound when the emulator produces audio faster than the device drains it.
The app reads queued_bytes() to decide when to run the next frame.
"""

from __future__ import annotations

import sdl2

SAMPLE_RATE = 32000
CHANNELS = 2
BYTES_PER_FRAME = CHANNELS * 2
DEVICE_BUFFER_FRAMES = 512
MAX_QUEUED_MS = 100
MAX_QUEUED_BYTES = SAMPLE_RATE * BYTES_PER_FRAME * MAX_QUEUED_MS // 1000


def admit(queued_bytes: int, incoming_bytes: int, limit: int = MAX_QUEUED_BYTES) -> bool:
    """True if the incoming block keeps the queue within the cap."""
    return queued_bytes + incoming_bytes <= limit


def _sdl_error() -> str:
    return sdl2.SDL_GetError().decode("utf-8", "replace")


class AudioOut:
    def __init__(self) -> None:
        self.device = 0
        self.dropped_blocks = 0
        self._audio_started = False
        if sdl2.SDL_InitSubSystem(sdl2.SDL_INIT_AUDIO) != 0:
            raise RuntimeError(f"SDL audio init failed: {_sdl_error()}")
        self._audio_started = True
        desired = sdl2.SDL_AudioSpec(SAMPLE_RATE, sdl2.AUDIO_S16LSB, CHANNELS, DEVICE_BUFFER_FRAMES)
        self.device = sdl2.SDL_OpenAudioDevice(None, 0, desired, None, 0)
        if self.device == 0:
            err = _sdl_error()
            self.close()
            raise RuntimeError(f"SDL audio device failed: {err}")
        sdl2.SDL_PauseAudioDevice(self.device, 0)

    def queued_bytes(self) -> int:
        """Bytes waiting in the device queue. The app paces frames with this."""
        if not self.device:
            return 0
        return sdl2.SDL_GetQueuedAudioSize(self.device)

    def queue(self, interleaved: bytes) -> bool:
        if not interleaved:
            return True
        queued = sdl2.SDL_GetQueuedAudioSize(self.device)
        if not admit(queued, len(interleaved)):
            self.dropped_blocks += 1
            return False
        if sdl2.SDL_QueueAudio(self.device, interleaved, len(interleaved)) != 0:
            raise RuntimeError(f"SDL queue failed: {_sdl_error()}")
        return True

    def close(self) -> None:
        if self.device:
            sdl2.SDL_CloseAudioDevice(self.device)
            self.device = 0
        if self._audio_started:
            sdl2.SDL_QuitSubSystem(sdl2.SDL_INIT_AUDIO)
            self._audio_started = False
