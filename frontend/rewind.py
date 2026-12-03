"""Rewind history: a fixed-capacity ring of save-state blobs."""
from __future__ import annotations

from collections import deque


class RewindBuffer:
    def __init__(self, capacity: int = 600) -> None:
        if capacity < 1:
            raise ValueError("capacity must be at least 1")
        self._states: deque[bytes] = deque(maxlen=capacity)

    def push(self, state: bytes) -> None:
        """Adds the newest snapshot. The oldest falls off when the buffer is full."""
        self._states.append(state)

    def pop_latest(self) -> bytes | None:
        """Removes and returns the newest snapshot, or None if the buffer is empty."""
        if not self._states:
            return None
        return self._states.pop()

    def __len__(self) -> int:
        return len(self._states)