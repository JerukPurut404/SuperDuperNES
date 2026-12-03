"""Save-state and battery-save file helpers (desktop only)."""
from __future__ import annotations

import os
from pathlib import Path


def write_bytes_atomic(path: Path, data: bytes) -> None:
    """Writes to a temp file, then renames it into place. A crash mid-write
    cannot leave a half-written save."""
    path = Path(path)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_bytes(data)
    os.replace(tmp, path)


def read_optional(path: Path) -> bytes | None:
    path = Path(path)
    return path.read_bytes() if path.is_file() else None