"""Desktop entry point. Milestone 1: loads the core and reports status."""
from __future__ import annotations

import argparse
from pathlib import Path

import sdnes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="superdupernes")
    parser.add_argument("rom", nargs="?", type=Path, help="optional .sfc/.smc ROM")
    args = parser.parse_args(argv)

    rom_bytes = args.rom.read_bytes() if args.rom else None
    machine = sdnes.Machine(rom_bytes)
    print(f"SuperDuperNES core {sdnes.__version__}; ROM bytes: {machine.rom_size()}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())