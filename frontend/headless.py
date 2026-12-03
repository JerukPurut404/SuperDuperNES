"""Headless frame loop.

Runs the core one video frame at a time, with no window, no audio device,
and no wall-clock timing. Each frame is one `run_until` call into Rust, so
Python makes one call per frame, not one per instruction.

Targets are absolute master-clock values. A `run_until` call can overshoot
its target by part of one instruction. The next target is computed from the
previous target, not from the clock, so that overshoot never accumulates.

This module imports nothing from a display or audio library.
"""

LINES_PER_FRAME = 262
LINE_CLOCKS = 1364  # ASSUMPTION: matches core/src/frame.rs
FRAME_CLOCKS = LINES_PER_FRAME * LINE_CLOCKS  # 357_368 master clocks


class HeadlessRunner:
    """Advances a `sdnes.Machine` by whole frames."""

    def __init__(self, machine):
        self._machine = machine
        # The frame clock runs only after start_video(). Call it once, here.
        machine.start_video()
        self._target = machine.clock()

    @property
    def target(self) -> int:
        """Master-clock value at which the last completed frame ended."""
        return self._target

    def run_frame(self) -> int:
        """Runs one frame. Returns the master clocks the call consumed."""
        next_target = self._target + FRAME_CLOCKS
        # Commit the new target only after the run succeeds. If an opcode is
        # not implemented, the target still matches the last good frame.
        cycles = self._machine.run_until(next_target)
        self._target = next_target
        return cycles

    def run_frames(self, count: int) -> int:
        """Runs `count` frames. Returns the total master clocks consumed."""
        if count < 0:
            raise ValueError(f"frame count must be 0 or more; got {count}")
        return sum(self.run_frame() for _ in range(count))