# SuperDuperNES

A from-scratch SNES emulator: a deterministic Rust core, a PyO3 binding layer, and
a Python desktop frontend. Original implementation, written against hardware
documentation and test behavior. No code copied from other emulators.

## Layout

| Path | Language | Role |
|---|---|---|
| `core/` (crate `sdnes-core`) | Rust | Emulator. No platform dependencies. |
| `bindings-python/` (crate `sdnes-bindings-python`) | Rust | PyO3 wrapper; produces the `sdnes` module. |
| `frontend/` | Python | Application, display, audio, UI, rewind. |
| `desktop_platform/` | Python | Files, input mapping. |
| `tests/` | Python | pytest suites that call the core through the bindings. |

## Architecture rules

- **Core is pure.** No filesystem, threads, clocks, or printing in emulation code.
  The same crate will later build as a cdylib for Android.
- **State is data.** Machine state is plain numbers plus fixed or growable byte
  storage. No object graphs, no hidden state, no interior mutability.
- **Save states** are a magic header, a version, and length-prefixed chunks
  (`CPU `, `BUS `, `SCHD`). Output is deterministic, so saving twice gives identical bytes.
- **Time** is counted in master-clock cycles (21.477272 MHz). Events live in a
  min-heap ordered by (time, sequence), so same-time events fire in insertion order.
- **Bus** is LoROM first, with 128 KB WRAM, mirrors, configurable open bus, and
  per-region access costs charged to the clock.

## Status: Milestone 1

- [x] Workspace skeleton (Rust core and bindings, Python frontend and platform, tests)
- [x] 65C816 register model: A/B/C, X/Y, DB, DP, SP, PB, PC, all flags, E-mode rules
- [x] LoROM bus: WRAM mirrors, full 128 KB WRAM, ROM windows, header stripping, open bus, access costs
- [x] Scheduler with deterministic tie-breaking
- [x] Save-state container and round trip
- [ ] Addressing modes (milestone 2)
- [ ] ADC/SBC binary and decimal (milestone 2)
- [ ] Opcode families: load/store, INC/DEC, transfers, stack, branches, JMP/JSR/RTS (milestone 3)
- [ ] Per-access event dispatch, DMA, IRQ/NMI (after Decision 1 below)
- [ ] PPU, APU, joypad registers

## Build and test

Requirements: Rust (stable), Python 3.10+, and a virtual environment.

```bash
# Rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sdnes-core          # not `cargo test --workspace`; see note below

# Python extension and tests
python -m venv .venv && source .venv/bin/activate   # Windows: .venv\Scripts\activate
pip install maturin pytest numpy
maturin develop
pytest

# Run (ROM optional; you supply your own)
python -m frontend.app path/to/game.sfc
```

The bindings crate builds with `extension-module`, so its Rust test binaries
don't link. `cargo test -p sdnes-core` covers all the Rust logic.

## Open questions

See the decisions list in the milestone reply. Summaries:

1. Event timing: dispatch at instruction boundaries, or on every bus access?
2. Cycle values: verify the 6/8/12 table against a timing reference.
3. Save-state ROM identity: size only for now; CRC32 is the likely next step.
4. Transactional `load_state`.

## Run it

Run these from the repo root and paste anything that fails:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sdnes-core

python -m venv .venv && source .venv/bin/activate   # Windows: .venv\Scripts\activate
pip install maturin pytest numpy
maturin develop
pytest
```

If `cargo fmt --check` complains, run `cargo fmt --all` and it will fix formatting. Clippy warnings are a real signal, so I'd rather you show me the warning than suppress it.


## Next

Once `cargo test -p sdnes-core` and `pytest` pass, milestone 2 covers all 24 addressing modes (with direct-page wrap and bank-wrap rules), then ADC/SBC in binary and decimal mode for 8 and 16 bits, with tests for the BCD edge cases and the M/X flag combinations. Send me the output of the run commands, plus your answers to the decisions above.