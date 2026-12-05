"""Desktop entry point: one window, one audio device, one frame loop.

Each iteration runs one frame in the core, sends the framebuffer to the window,
and sends the frame's audio to the device. Frames are paced against the wall
clock at the SNES frame rate. Escape or closing the window ends the loop.
This is the only module that joins the SDL frontend to the core.
"""

from __future__ import annotations

import argparse
import ctypes
import sys
import time
from contextlib import ExitStack
from pathlib import Path

import sdl2
import sdnes

from frontend.audio import AudioOut
from frontend.convert import planar_to_interleaved
from frontend.display import Display
from frontend.headless import FRAME_CLOCKS, HeadlessRunner

MASTER_CLOCK_HZ = 21_477_272  # ASSUMPTION: NTSC master clock; not yet checked against a second source
FRAME_SECONDS = FRAME_CLOCKS / MASTER_CLOCK_HZ  # about 0.01664 s, about 60.1 Hz
MAX_LAG_SECONDS = 0.1  # if this far behind, restart the pacing clock rather than catch up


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


def run_session(
    machine: sdnes.Machine,
    *,
    frames: int | None = None,
    scale: int = 3,
    audio_enabled: bool = True,
) -> int:
    """Runs frames into a window (and an audio device) until done. Returns frames run.

    frames=None runs until the window is closed. The core's audio queue is drained
    every frame even when audio is disabled, so it cannot fill up.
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
            runner.run_frame()
            display.present(machine.get_framebuffer())
            planar = machine.get_audio()
            if audio is not None:
                audio.queue(planar_to_interleaved(planar))
            frames_run += 1
            deadline += FRAME_SECONDS
            now = time.perf_counter()
            if deadline > now:
                time.sleep(deadline - now)
            elif now - deadline > MAX_LAG_SECONDS:
                deadline = now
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
