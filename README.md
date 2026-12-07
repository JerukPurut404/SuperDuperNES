# SuperDuperNES


A from-scratch SNES emulator with a deterministic Rust core, a PyO3 binding
layer, and a Python desktop frontend.


It is an original implementation written against hardware documentation and
test behaviour. No code is copied from other emulators, and no ROM is included
in this repository. Users supply their own legally obtained ROM files.


## Progress


**Overall:** `██████████████░░░░░░` **approximately 70%**


This is a rough feature-weighted estimate, not a game-compatibility score.


| Area | Progress | Status |
|---|---:|---|
| Core foundation | 100% | Workspace, scheduler, deterministic state, save-state container |
| 65C816 CPU | 90% | Extensive opcode coverage, including MVN/MVP (operand order and cycle counts unverified) |
| Bus, DMA and HDMA | 100% | LoROM, WRAM, mirrors, DMA, HDMA and cartridge SRAM |
| PPU | 45% | Registers, VRAM/CGRAM/OAM ports, mode 1 backgrounds, TM/TS, colour math in the math window; no sprites |
| APU | 95% | All 256 SPC700 opcodes, IPL ROM, S-DSP voices, BRR, envelope and echo |
| Desktop frontend | 60% | SDL display, SDL audio and frame loop; input and saves still pending |
| Android | 0% | Planned after the desktop frontend is usable |


Current snapshot, as of the 7f follow-up commit:


- **458 Rust tests passing**
- **117 pytest tests passing**
- The repository builds and tests without any ROM present.
- Super Mario World boots, produces audio and draws its title-screen backgrounds.
- Sprites are not drawn yet, so Mario, enemies and the Nintendo logo are missing.
- Two title-screen effects are not understood yet: per-line window changes and the circle transition.


## Layout


| Path | Language | Role |
|---|---|---|
| `core/` (crate `sdnes-core`) | Rust | Emulator core. No platform dependencies. |
| `bindings-python/` (crate `sdnes-bindings-python`) | Rust | PyO3 wrapper producing the `sdnes` Python module. |
| `frontend/` | Python | Application, display, audio, input handling, UI and rewind. |
| `desktop_platform/` | Python | Desktop file handling and input definitions. |
| `tests/` | Python | pytest suites exercising the Rust core through the bindings. |
| `RUST-NOTES.md` | Markdown | Implementation notes and the list of unverified assumptions. |


## Architecture rules


- **The core is pure.** Emulation code uses no filesystem, threads, wall-clock
  time, printing or platform APIs.
- **State is data.** Machine state consists of plain numbers and byte storage:
  no object graphs, hidden state or interior mutability.
- **Deterministic scheduling.** Events are ordered by absolute master-clock
  time and insertion sequence.
- **Save states are versioned data.** They use the `SDNESv01` magic,
  `STATE_VERSION` 19, and length-prefixed chunks:
  `CPU `, `BUS `, `SREG`, `DMA `, `PPU `, `APU ` and `SCHD`.
- **Python is the frontend boundary.** The desktop application talks to the
  core only through the PyO3 `sdnes.Machine` API.
- **Android remains possible.** The public core API uses plain values and byte
  buffers, so it can later be exposed through a cdylib, UniFFI or a JNI shim.


## What works


- [x] Rust workspace with `sdnes-core` and PyO3 bindings
- [x] 65C816 registers, addressing modes, flags and interrupts
- [x] LoROM bus, 128 KB WRAM, mirrors and cartridge SRAM
- [x] Deterministic event scheduler
- [x] General DMA and HDMA
- [x] Versioned, transactional save states
- [x] PPU registers and VRAM/CGRAM/OAM ports
- [x] Background mode 1 rendering into a 256×224 BGR555 framebuffer
- [x] Background layers gated by TM (main screen) and TS (subscreen)
- [x] Wide and tall background maps
- [x] Colour math on the backdrop and BG layers, limited to the math window
- [x] SPC700 CPU with all 256 opcodes implemented
- [x] Original IPL boot ROM behaviour
- [x] S-DSP voices, BRR decoding, envelopes, noise, pitch and echo
- [x] SDL2 display output
- [x] SDL2 queued audio output at 32 kHz stereo
- [x] Wall-clock-paced desktop frame loop


## Known gaps


- [ ] Sprites (OBJ) and OAM drawing. Needed for Mario, enemies and the logo.
- [ ] Nintendo logo screen and circle transition missing from Super Mario World. Cause not confirmed.
- [ ] Per-line window writes on the title screen: channel 7 HDMA (table $00927C, dest $2126/$2127) confirmed; the game code that fills the table is not identified.
- [ ] CGWSEL colour-math regions (bits 5-4 prevent, 7-6 clip): regions confirmed by a second source; numeric encodings still ASSUMPTION.
- [ ] Window selector bits (enable bit 1, invert bit 0): from the supplied reference and covered by tests; no second source for the numeric encodings.
- [ ] BG/OBJ window masks, TMW and TSW
- [ ] PPU modes 0 and 2–7, mosaic and offset-per-tile
- [ ] MVN/MVP operand order and cycle counts unverified against the W65C816S table
- [ ] Super Bomberman 2: black screen and no audio, not yet investigated
- [ ] Keyboard and controller input mapping
- [ ] Save-state hotkeys and persistent SRAM files
- [ ] Rewind and frontend UI
- [ ] Multiply/divide timing: results are set at the write; the 8- and 16-cycle waits are not modelled (ASSUMPTION)
- [ ] Android build and frontend


## Build and test


Requirements:


- Rust stable
- Python 3.10 or newer
- A Python virtual environment


```bash
python3 -m venv .venv
source .venv/bin/activate       # Windows: .venv\Scripts\activate


python -m pip install 'maturin>=1.5,<2' pytest numpy
python -m pip install 'pysdl2>=0.9.16' 'pysdl2-dll>=2.28'


cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p sdnes-core


maturin develop
python -m pytest -q
```


Use `cargo test -p sdnes-core`, not `cargo test --workspace`. The bindings
crate uses PyO3's `extension-module` feature, so its Rust test binaries do not
link in the normal way. The core crate contains the Rust logic and its tests.


The tests create synthetic ROM data where needed. They do not require a
commercial ROM.


## Run


Supply your own `.sfc` or `.smc` file:


```bash
python -m frontend.app "path/to/game.sfc"
```


Run a fixed number of frames:


```bash
python -m frontend.app "path/to/game.sfc" --frames 300
```


Disable audio:


```bash
python -m frontend.app "path/to/game.sfc" --no-audio
```


At present, Escape or closing the window exits. Keyboard-to-joypad mapping has
not been implemented yet.


## Development notes


See `RUST-NOTES.md` for implementation notes, design decisions and every
unverified timing or hardware-layout assumption. Values that have not been
checked against a reliable source are marked `ASSUMPTION` in both the code and
the notes.


## Licence


See `LICENSE`.