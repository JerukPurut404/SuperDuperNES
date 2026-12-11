# SuperDuperNES


A from-scratch SNES emulator with a deterministic Rust core, a PyO3 binding
layer, and a Python desktop frontend.


It is an original implementation written against hardware documentation and
test behaviour. No code is copied from other emulators, and no ROM is included
in this repository. Users supply their own legally obtained ROM files.


## Progress


**Overall:** `███████████████░░░░░` **approximately 75%**


This is a rough feature-weighted estimate, not a game-compatibility score.


| Area | Progress | Status |
|---|---:|---|
| Core foundation | 100% | Workspace, scheduler, deterministic state, save-state container |
| 65C816 CPU | 90% | Extensive opcode coverage, including MVN/MVP (operand order and cycle counts unverified) |
| Bus, DMA, HDMA and joypad ports | 95% | LoROM and HiROM with header selection, WRAM, mirrors, general DMA, HDMA, cartridge SRAM, manual controller ports `$4016`/`$4017` (pad 2 empty by default), auto-joypad registers; `$4212` bits 0 and 6 not modelled |
| PPU | 70% | Registers, VRAM/CGRAM/OAM ports, modes 0-4 and 7 rendering (mode 0 four BGs, modes 2 and 4 with offset-per-tile, 8bpp and direct colour in modes 3-4), mode 7 plane (partial), TM/TS, colour math in the math window; BG and OBJ window masks through TMW/TSW (BG3 and BG4 `$2124` selector bits confirmed by snes9x; OBJ window 2 bits and WBGLOG/WOBJLOG logic fields ASSUMPTION); hi-res modes 5 and 6 rendered at 512 columns (no frame check yet; mode 6 column step pending) |
| APU | 95% | All 256 SPC700 opcodes, original IPL boot ROM (block upload protocol), S-DSP voices, BRR, envelope and echo |
| Desktop frontend | 70% | SDL display, SDL audio, frame loop, keyboard-to-joypad mapping (Return and keypad Enter both send Start); saves, rewind and UI pending |
| Android | 0% | Planned after the desktop frontend is usable |


Current snapshot:


- **599 Rust tests passing** (`cargo test -p sdnes-core`).
- **130 pytest tests passing** on the current tree.
- The repository builds and tests without any ROM present.
- **Super Bomberman 2 (USA)** is playable. Buttons and gameplay were confirmed in the desktop window.
- **Tetris Attack** and **Puzzle Bobble (Bust-A-Move)** run in the desktop window with no issues reported.
- **Super Mario World (USA)** boots, produces audio, draws the title screen with sprites and the Nintendo logo, plays with the keyboard, and the circle transition works. One known problem is being checked: the "pick up a shell" popup (Yoshi's Island 1) now draws its text in front of sprites on the probed frame. See the investigation under Known gaps.


## Layout


| Path | Language | Role |
|---|---|---|
| `core/` (crate `sdnes-core`) | Rust | Emulator core. No platform dependencies. |
| `bindings-python/` (crate `sdnes-bindings-python`) | Rust | PyO3 wrapper producing the `sdnes` Python module. |
| `frontend/` | Python | Application, display, audio, input handling, UI and rewind. |
| `desktop_platform/` | Python | Desktop file handling and input definitions. |
| `tests/` | Python | pytest suites exercising the Rust core through the bindings. |
| `scripts/` | Python | Diagnostic probes and analysis. Not yet tracked in git. |
| `RUST-NOTES.md` | Markdown | Implementation notes and the list of unverified assumptions. |


## Architecture rules


- **The core is pure.** Emulation code uses no filesystem, threads, wall-clock
  time, printing or platform APIs.
- **State is data.** Machine state consists of plain numbers and byte storage:
  no object graphs, hidden state or interior mutability.
- **Deterministic scheduling.** Events are ordered by absolute master-clock
  time and insertion sequence.
- **Save states are versioned data.** They use the `SDNESv01` magic,
`STATE_VERSION` 24, and length-prefixed chunks: `CPU `, `BUS `, `SREG`,
`DMA `, `PPU `, `APU ` and `SCHD`.
- **Python is the frontend boundary.** The desktop application talks to the
  core only through the PyO3 `sdnes.Machine` API.
- **Android remains possible.** The public core API uses plain values and byte
  buffers, so it can later be exposed through a cdylib, UniFFI or a JNI shim.


## What works


- [x] Rust workspace with `sdnes-core` and PyO3 bindings
- [x] 65C816 registers, addressing modes, flags and interrupts
- [x] LoROM and HiROM cartridges with header selection
- [x] 128 KB WRAM, mirrors and cartridge SRAM
- [x] Deterministic event scheduler
- [x] General DMA and HDMA
- [x] Versioned, transactional save states
- [x] PPU registers and VRAM/CGRAM/OAM ports
- [x] Framebuffer 512×224 BGR555; 256-column modes are pixel-doubled
- [x] Background mode 1 rendering into that framebuffer
- [x] Background modes 0 to 4 and 7 rendering: mode 0 with four BGs, modes 2 and 4 with offset-per-tile, modes 3 and 4 with 8bpp and direct colour
- [x] Hi-res modes 5 and 6 rendered at 512 columns (no frame check yet)
- [x] BG vertical offset of output row + 1, as in snes9x
- [x] Scroll registers share one write latch, as in snes9x; mode 7 keeps its own latch
- [x] Sprite (OBJ) rendering with the OBSEL size and name-base settings
- [x] Per-line sprite selection with the 32-sprite and 34-slice limits; range and time overflow flags in STAT77 (`$213E`)
- [x] Background and sprite layers gated by TM (main screen) and TS (subscreen)
- [x] Wide and tall background maps
- [x] Mode 7 registers, live multiply, plane fetch with flips, centre and repeat modes, drawn as one BG1 layer
- [x] Colour math on the backdrop, BG layers and mode 7 plane, limited to the math window
- [x] Window masks through TMW (main screen) and TSW (subscreen), applied per layer
- [x] Manual controller serial port at `$4016`/`$4017` (strobe, 16-bit serial read)
- [x] Pad 1 auto-read sets its serial read count as snes9x does; pad 2 is empty by default and reads zero data bits
- [x] Auto-joypad registers `$4218`–`$421F` filled each frame
- [x] SPC700 CPU with all 256 opcodes implemented
- [x] SPC700 power-on state as in snes9x (PSW `$02`)
- [x] Original IPL boot ROM, following the documented block upload protocol
- [x] S-DSP voices, BRR decoding, envelopes, noise, pitch and echo
- [x] SDL2 display output
- [x] SDL2 queued audio output at 32 kHz stereo
- [x] Keyboard-to-joypad mapping in the desktop frontend; Return and keypad Enter both send Start
- [x] Desktop frame loop: paced by the audio queue when audio is on, by wall-clock time when it is off
- [x] Super Bomberman 2 (USA) playable
- [x] Super Mario World circle transition


## Known gaps


### Super Mario World popup


The "pick up a shell" popup (Yoshi's Island 1) was drawn partly behind the
yellow box and cloud-floor sprites. With TMW applied, the text is in front on the probed frame. Findings:


- [x] The white text is on BG3. Removing BG3 from the frame removes it.
- [x] Text draws in front of the sprites with TMW set (probe frame 4617, one run).
  The black box is the window-1 area where BG1 and the sprites are clipped. Its
  colour source is not separately confirmed (ASSUMPTION).
- [x] Window 1 changes per output line (line probe): x 48..208 from line 39 to
  117, empty from line 118 (`WH0` `$FF`, `WH1` `$00`).
- [x] Writes to `$2123`, `$2124`, `$212E` and `$212F` are stored and applied per
  layer. With TMW set, the popup text draws in front of the sprites on the probed frame.
- Probes: `scripts/popup_probe.py` (PPU state dump), `scripts/layer_probe.py`
  (single-layer renders), `scripts/layer_analyse.py` (pixel analysis).


### Other game-specific


- [ ] Per-line window writes: channel 7 HDMA (table `$00927C`, destination
`$2126`/`$2127`) is confirmed; the game code that fills the table is not
  identified.


### Hardware and timing


- [ ] `$4212` bits 0 (auto-joypad busy) and 6 (H-blank) are not modelled; the
  register returns `$80`. Auto-joypad timing (snes9x runs it at V+3) is
  ASSUMPTION.
- [ ] `$421A`/`$421B` still show the pad 2 button word when pad 2 is empty;
  snes9x writes 0. The frontend keeps pad 2 at 0, so nothing is visible yet.
- [ ] Multitap (MP5) and pads 3 and 4 are not modelled.
- [ ] Per-line timing: window and HDMA timing relative to scanlines is
  unverified (ASSUMPTION).
- [ ] Multiply/divide timing: results are set at the write; the 8- and 16-cycle
  waits are not modelled (ASSUMPTION).
- [ ] MVN/MVP operand order and cycle counts unverified against the W65C816S
  table.


### PPU


- [ ] BG3 and BG4 `$2124` selector bits are confirmed by the snes9x relay
  (`ppu.cpp` L643-655). OBJ `$2125` bits, the WBGLOG/WOBJLOG logic fields and
  the BG4 logic field (`WBGLOG` bits 7-6) remain ASSUMPTION. BG1 and BG2
  selector bits match the snes9x `$2123` relay; the probe frame exercises
  window 1 only.
- [ ] Mode 7: no BG2 EXTBG or mosaic. EXTBG draws through the BG2 clip table
  in snes9x; direct-colour mode (`$2130` bit 0) not yet checked. The plane
  takes the BG1 window mask, as snes9x does (relayed; one unit test, no game
  frame).
- [ ] Hi-res modes 5 and 6 are rendered at 512 columns with no frame check
  yet. The mode 6 offset-per-tile column step still follows BG3 tile size
  (16 px when BG3 is big); hi-res needs 8 px, planned for 8d step 3. Hi-res
  sprite pixels and subscreen blend gating are open snes9x questions.
  Interlace (448-row output in snes9x) and mosaic are not modelled.
- [ ] Hi-res output is shown downsampled in the 256-column window
  (`DISPLAY_COLUMNS = FB_WIDTH // 2`); this is the 8d decision.
- [ ] No complete frame check for modes 0, 2 and 4: mode 0 has none yet; modes
  2 and 4 are partial (no discriminating mode 4 offset-per-tile frame found).
- [ ] Sprite OAM priority rotation (`$2103` bit 7) deferred.
- [ ] CGWSEL colour-math regions: regions confirmed by a second source;
  numeric encodings still ASSUMPTION.
- [ ] Window selector bits (enable bit 1, invert bit 0): taken from the
  supplied reference and covered by tests; no second source for the numeric
  encodings.


### Frontend and tooling


- [ ] Gamepad (controller) input not supported.
- [ ] `audio_dropped` reports large counts in headless runs. Suspected cause:
  the headless path does not drain the audio queue. Not yet fixed.
- [ ] Python `sdnes.Machine(rom)` stays in forced blank until `start_video()`
  is called. The fix (a README usage example, or automatic start in the
  binding) is not decided. `HeadlessRunner` already calls it.
- [ ] Save-state hotkeys and persistent SRAM files.
- [ ] Rewind and frontend UI.
- [ ] Cycle timing audit.
- [ ] Android build and frontend.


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


maturin develop --release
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


Keyboard controls:


| Keyboard | SNES pad |
|---|---|
| Arrow keys | Up, Down, Left, Right |
| Z | B |
| X | A |
| A | Y |
| S | X |
| Q | L |
| W | R |
| Return or keypad Enter | Start |
| Right Shift | Select |
| Escape or closing the window | Exit |


## Development notes


See `RUST-NOTES.md` for implementation notes, design decisions and every
unverified timing or hardware-layout assumption. Values that have not been
checked against a reliable source are marked `ASSUMPTION` in both the code and
the notes. Diagnostic scripts in `scripts/` are not yet part of the repository.


## Licence


See `LICENSE`.
