"""Desktop entry point: one window, one audio device, one frame loop.

Each iteration runs one frame in the core, sends the framebuffer to the window,
and sends the frame's audio to the device. Pacing has two modes:

- With audio on, the sound device is the clock. A frame runs only while the
  device queue holds less than AUDIO_TARGET_MS of sound, so a slow frame cannot
  empty the queue.
- With audio off, frames are paced against the wall clock at the SNES frame rate.

Escape or closing the window ends the loop. This is the only module that joins
the SDL frontend to the core.
"""

from __future__ import annotations

import argparse
import ctypes
import sys
import time
import warnings
from contextlib import ExitStack
from pathlib import Path

with warnings.catch_warnings():
    # pysdl2 announces its pysdl2-dll binaries on import. The notice is harmless.
    warnings.filterwarnings("ignore", message="Using SDL2 binaries", category=UserWarning)
    import sdl2

import sdnes
from desktop_platform.inputs import pad_bits
from frontend.audio import BYTES_PER_FRAME, SAMPLE_RATE, AudioOut
from frontend.convert import planar_to_interleaved
from frontend.display import Display
from frontend.headless import FRAME_CLOCKS, HeadlessRunner

MASTER_CLOCK_HZ = 21_477_272  # ASSUMPTION: NTSC master clock; not yet checked against a second source
FRAME_SECONDS = FRAME_CLOCKS / MASTER_CLOCK_HZ  # about 0.01664 s, about 60.1 Hz
MAX_LAG_SECONDS = 0.1  # if this far behind, restart the pacing clock rather than catch up
AUDIO_TARGET_MS = 60  # ASSUMPTION: chosen by hand; tune after play tests
AUDIO_TARGET_BYTES = SAMPLE_RATE * BYTES_PER_FRAME * AUDIO_TARGET_MS // 1000  # 7680 bytes
AUDIO_WAIT_SECONDS = 0.002  # how long to wait before rechecking a full queue

# SDL key for each pad button. Arrow keys form the d-pad.
KEY_SCANCODES = {
    "UP": sdl2.SDL_SCANCODE_UP,
    "DOWN": sdl2.SDL_SCANCODE_DOWN,
    "LEFT": sdl2.SDL_SCANCODE_LEFT,
    "RIGHT": sdl2.SDL_SCANCODE_RIGHT,
    "B": sdl2.SDL_SCANCODE_Z,
    "A": sdl2.SDL_SCANCODE_X,
    "Y": sdl2.SDL_SCANCODE_A,
    "X": sdl2.SDL_SCANCODE_S,
    "L": sdl2.SDL_SCANCODE_Q,
    "R": sdl2.SDL_SCANCODE_W,
    "START": sdl2.SDL_SCANCODE_RETURN,
    "SELECT": sdl2.SDL_SCANCODE_RSHIFT,
}

# Extra keys for a button. Keypad Enter sends START, as Return does.
KEY_ALIASES = {
    "START": (sdl2.SDL_SCANCODE_KP_ENTER,),
}


def _key_held(keys, name: str) -> bool:
    """True if the main key or any alias for this button is held."""
    codes = (KEY_SCANCODES[name], *KEY_ALIASES.get(name, ()))
    return any(keys[code] != 0 for code in codes)


def _keyboard_pad() -> int:
    """Pad bits for the keys held now. SDL refreshes this state as the event queue is polled."""
    keys = sdl2.SDL_GetKeyboardState(None)
    return pad_bits(lambda name: _key_held(keys, name))


def _quit_requested() -> bool:
    """Drains the SDL event queue. True if the window was closed or Escape was pressed."""
    event = sdl2.SDL_Event()
    quit_requested = False
    while sdl2.SDL_PollEvent(ctypes.byref(event)) != 0:
        if event.type == sdl2.SDL_QUIT:
            quit_requested = True
        elif event.type == sdl2.SDL_KEYDOWN and event.key.keysym.sym == sdl2.SDLK_ESCAPE:
            quit_requested = True
    return quit_requested


def audio_is_full(queued_bytes: int, target_bytes: int = AUDIO_TARGET_BYTES) -> bool:
    """True when the device already holds the target amount of sound.

    The loop waits instead of running a frame while this is True.
    """
    return queued_bytes >= target_bytes


def _wait_for_next_frame(deadline: float) -> float:
    """Sleeps until the next wall-clock frame deadline. Returns that deadline."""
    deadline += FRAME_SECONDS
    now = time.perf_counter()
    if deadline > now:
        time.sleep(deadline - now)
    elif now - deadline > MAX_LAG_SECONDS:
        deadline = now
    return deadline


def run_session(
    machine: sdnes.Machine,
    *,
    frames: int | None = None,
    scale: int = 3,
    audio_enabled: bool = True,
) -> int:
    """Runs frames into a window (and an audio device) until done. Returns frames run.

    frames=None runs until the window is closed. With audio on, frames wait while
    the device queue is full. With audio off, the core's audio queue is still
    drained every frame so it cannot fill up.
    """
    runner = HeadlessRunner(machine)
    frames_run = 0
    with ExitStack() as stack:
        display = Display(scale=scale)
        stack.callback(display.close)
        audio = None
        if audio_enabled:
            audio = AudioOut()
            stack.callback(audio.close)
        deadline = time.perf_counter()
        while frames is None or frames_run < frames:
            if _quit_requested():
                break
            if audio is not None and audio_is_full(audio.queued_bytes()):
                time.sleep(AUDIO_WAIT_SECONDS)
                continue
            machine.set_buttons(0, _keyboard_pad())
            runner.run_frame()
            display.present(machine.get_framebuffer())
            planar = machine.get_audio()
            if audio is not None:
                audio.queue(planar_to_interleaved(planar))
            frames_run += 1
            if audio is None:
                deadline = _wait_for_next_frame(deadline)
    return frames_run


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="superdupernes")
    parser.add_argument("rom", nargs="?", type=Path, help="optional .sfc/.smc ROM")
    parser.add_argument(
        "--frames",
        type=int,
        default=None,
        help="stop after this many frames (default: run until closed)",
    )
    parser.add_argument("--scale", type=int, default=3, help="integer window scale (default 3)")
    parser.add_argument("--no-audio", action="store_true", help="do not open an audio device")
    args = parser.parse_args(argv)
    if args.frames is not None and args.frames < 0:
        parser.error("--frames must be 0 or more")
    if args.scale < 1:
        parser.error("--scale must be 1 or more")
    rom = args.rom.read_bytes() if args.rom else None
    print(f"SuperDuperNES core {sdnes.__version__}; ROM bytes: {len(rom) if rom else 0}")
    machine = sdnes.Machine(rom)
    try:
        ran = run_session(
            machine,
            frames=args.frames,
            scale=args.scale,
            audio_enabled=not args.no_audio,
        )
    except NotImplementedError as err:
        print(f"stopped: {err}", file=sys.stderr)
        return 1
    print(f"ran {ran} frame(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
