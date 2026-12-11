# SuperDuperNES: Rust learning log

One entry per Rust concept introduced in Milestone 1, with the reason we used it here.

---

### 1. Cargo workspaces, crates, and lib targets
- **What:** `Cargo.toml` at the root lists member crates. Each crate has its own `Cargo.toml`.
  `[lib] crate-type` controls output: `rlib` for Rust linking, `cdylib` for a C-compatible library (Python, Android).
- **Why:** The core can compile with zero dependencies and no Python. The bindings crate
  depends on the core and adds PyO3.
- **Gotcha:** The core crate is named `sdnes-core`, not `core`. Rust already has a
  standard `core` crate, and a clash makes paths like `core::...` ambiguous.

### 2. Modules and visibility
- **What:** `mod bus;` loads `bus.rs` or `bus/mod.rs`. Items are private by default. `pub` exposes
  them to the parent. `pub use` re-exports them under a shorter path.
- **Why:** The layout matches the architecture. `bus::lorom` is an internal detail, and `Machine`
  is the public face of the crate.

### 3. Structs, `impl` blocks, and `Self`
- **What:** `struct` holds data, `impl` adds methods. `&self` reads, `&mut self` writes, and
  `self` consumes. `Self` is the type being implemented.
- **Why:** The 65C816 registers are one struct with a method per rule (for example,
  `acc_is_8bit`), so width rules live in one place.

### 4. Derive macros: `Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`, `Default`
- **What:** `#[derive(...)]` writes trait implementations for us.
- **Why:** `Copy` lets `let r = self.inner.cpu.regs;` copy the register struct (it's just numbers).
  `Debug` and `PartialEq` make `assert_eq!` work. `Default` gives `Scheduler::default()`.

### 5. Integer types, explicit widths, and `as` casts
- **What:** The CPU uses `u8`, `u16`, `u32`, `u64` on purpose. `as` truncates:
  `0x1234u16 as u8 == 0x34`. `u16::from(u8)` widens safely and can't truncate.
- **Why:** SNES arithmetic depends on exact widths. Debug builds panic on overflow
  with `+`, so code that expects wrapping says so with `wrapping_add` or masks.

### 6. Constants and fixed sizes
- **What:** `const` values are inlined at compile time. `vec![0; WRAM_SIZE]` allocates
  once, in `Bus::new`.
- **Why:** The hot path never allocates. I used `vec!` rather than `Box::new([0; N])`,
  because the latter builds the 128 KB array on the stack first, which is risky on
  threads with small stacks (Android).

### 7. Ownership and borrowing: disjoint field borrows
- **What:** `machine.cpu.reset(&machine.bus)` looks like two borrows of `machine`.
  Rust allows it because the borrows are of different fields.
  - *Conflict to watch for:* `machine.cpu.reset(&mut machine)` borrows all of `machine` mutably
    twice, so the compiler rejects it.
  - *Resolution 1:* borrow the specific fields: `machine.cpu.reset(&machine.bus)`.
  - *Resolution 2:* read a value into a local first, then call the method.

### 8. Slices and deref coercion
- **What:** `&[u8]` is a view of bytes. `&Vec<u8>` coerces to `&[u8]` automatically when passed to a function.
- **Why:** Functions accept any byte container without copying, and the save code can pass
  a `Vec` where a slice is expected.

### 9. Lifetimes, and why `StateReader` owns its bytes
- **What:** A struct holding `&'a [u8]` needs a lifetime parameter, and lifetimes spread
  through every type that touches it.
- **Why:** `StateReader` takes ownership of a `Vec<u8>` (one copy at load time). Save-state
  loads are rare, so the copy costs nothing, and the code stays simple. We can revisit if profiling says otherwise.

### 10. `Option` and `Result`, the `?` operator, and combinators
- **What:** `Option<T>` is `Some(T)` or `None`. `Result<T, E>` is `Ok(T)` or `Err(E)`.
  `?` returns early on `None` or `Err`. `ok_or`, `ok_or_else`, `map_err`, and `unwrap_or_else`
  convert between them.
- **Why:** Reads from a bad save state return errors, not panics. Unmapped memory returns
  `None`, so the bus decides what open bus means.

### 11. Enums and exhaustive `match`
- **What:** An enum is one of several named variants. `match` must cover every variant or
  the compiler refuses. `#[repr(u8)]` fixes the numeric value. `from_u8` converts back from a byte.
- **Why:** `Region` and `EventKind` are closed sets. If we add a region later, every
  `match` that needs updating becomes a compile error, not a runtime surprise.

### 12. `matches!` and range patterns
- **What:** `matches!(bank, 0x00..=0x3F | 0x80..=0xBF)` tests a pattern and returns a bool.
- **Why:** It's the most readable way to express "system bank" rules.

### 13. Heaps, `Reverse`, and tuple ordering
- **What:** `BinaryHeap` is a max-heap. `Reverse(x)` flips comparison, so the smallest pops first.
  Tuples compare field by field, so `(time, sequence, kind)` gives time order, then insertion order.
- **Why:** This replaces a hand-written `Ord` impl (the previous draft had one with a subtle
  bug risk). Derived ordering can't drift out of sync with the fields.

### 14. Closures and iterator adapters
- **What:** `|x| x + 1` is a closure. `map` transforms items, `collect` gathers them into a
  collection, `is_some_and` tests an `Option` without unwrapping it.
- **Why:** Concise and checked by the compiler. `sort` on the event list makes save output deterministic.

### 15. Unit tests next to the code
- **What:** `#[cfg(test)] mod tests { use super::*; #[test] fn ... }` compiles only under `cargo test`.
  `assert_eq!` needs `Debug` and `PartialEq`.
- **Why:** Tests sit beside the code they cover, and `use super::*` pulls in private items.

### 16. Doc comments and the `//!` vs `///` difference
- **What:** `//!` documents the enclosing module or crate. `///` documents the next item.
- **Why:** `cargo doc` generates API docs from them, and they explain why code is shaped the way it is.

### 17. PyO3 (`#[pyclass]`, `#[pymethods]`, `Bound`)
- **What:** `#[pyclass]` exposes a Rust struct as a Python class. `#[pymethods]` exposes its methods.
  `#[new]` is the constructor. `Bound<'py, T>` is a Python object tied to the GIL token `py`.
  `PyResult<T>` turns a Rust error into a Python exception via `map_err`.
- **Why:** The bindings only convert types and never hold emulation logic. `Option<&[u8]>` lets
  Python pass `None` or `bytes`.

## Lint suppressions
- clippy::useless_conversion on PyMachine (bindings-python): PyO3 0.22's
  #[pymethods] macro inserts PyErr -> PyErr conversions. Not our code.
  Revisit when PyO3 is upgraded.

## Unverified (check against a reference before relying on them)
- Internal cycles cost the program-region speed (cpu/access.rs, internal_cycle).
- Emulation-mode pointer wrap for (dp), (dp,X), (dp),Y when DL = 0 (cpu/addressing.rs).
- [dp] long pointers currently wrap inside the page in emulation mode. Not sure hardware does this.
- Decimal ADC: V is the signed-overflow formula applied to the decimal result.
- Decimal SBC: V comes from the binary subtraction.
- Decimal N and Z come from the decimal result (65C02/65816 behaviour, as I recall it).

## Milestone 3a: opcode dispatch

- **One `impl` block across several modules.** `Machine` methods live in `instructions/mod.rs`, `modes.rs`, `ops.rs`, `flow.rs`, and `stack.rs`. `pub(super)` makes a method visible to the parent module and its siblings, so the files can call each other without making everything public.
- **The `match` is the opcode table.** Each arm names the operation and the addressing mode. That makes it easy to check against a datasheet line by line.
- **`Result<(), Unimplemented>` makes "not written yet" visible.** An unknown opcode returns an error with its address. It never silently does nothing.
- **`let regs = self.cpu.regs;` copies a small `Copy` struct.** Indirect addressing needs both `&mut self` (to read memory) and the registers. The copy means the borrow checker never sees two overlapping borrows.
- **`unreachable!` is for impossible cases.** The dispatch never passes `Immediate` to the address helper, so a panic there would mean a code bug. It is not a runtime error path.
- **`value as u8` truncates on purpose.** It is safe only where the dropped bits are meant to go. The comments say so each time.
- **`wrapping_add_signed` and `swap_bytes`** are methods on the integer types. They wrap instead of panicking on overflow.

## Milestone 3b: branches, stack, jumps

- **Two-phase borrows.** `self.branch_8(!self.cpu.regs.flag_z)` compiles. Rust evaluates the argument, which reads `self`, before the mutable borrow for the method call takes effect. If it ever does not compile, bind the flag to a local first.
- **Sign extension.** `fetch8() as i8 as i16` first reinterprets the byte as signed, then widens it. Going straight to `i16` would zero-extend it.
- **Page-cross detection.** `(old ^ new) & 0xFF00 != 0` is true when the high bytes differ. XOR marks the changed bits, and the mask keeps only the high byte.
- **Shared helpers hide rules.** BRL called `branch_to`, which the 8-bit branches also use. The emulation-mode page penalty applied to BRL and broke its four-cycle count. Fix: give each opcode the timing it needs, and keep shared helpers to the rule they all share. When a test fails on one opcode, check which helper the opcode calls.
- **Stack pushes go high byte first.** Writing the high byte first means a little-endian read of the stack gives the right value. Pulls read in the reverse order.
- **`set_nz` exists twice** (in `ops.rs` and `stack.rs`). Merge them into one function in a later cleanup.

## Timing assumptions (unverified, marked ASSUMPTION in code)

- Internal cycles cost the program-region speed (PB:PC).
- Emulation-mode pointer wrap for (dp), (dp,X), and (dp),Y when DL = 0. Also applies to [dp] in emulation mode, which may not match hardware.
- Decimal ADC: V uses the signed-overflow formula on the decimal result. Decimal SBC: V comes from the binary subtraction. N and Z come from the decimal result.
- Page-crossing indexed read: one extra internal cycle.
- Read-modify-write: one internal cycle between read and write. 16-bit writes low byte first.
- REP and SEP: one internal cycle each. XCE: one internal cycle.
- TAX reads all of C when the index is 16-bit, regardless of M.
- TCS sets no flags. TCD, TDC, and TSC set N/Z from the 16-bit result. XBA sets N/Z from the new low byte.
- A 16-bit access starting at $FFFF does not wrap inside bank 0 yet.
- PEI with DL nonzero: the extra cycle is not modelled.
- Taken branch: one internal cycle. In emulation mode, a page-crossing taken branch adds one more. BRL is 4 cycles with no page penalty.
- Stack pushes and pulls: PHA is 3 cycles (8-bit) or 4 (16-bit). PLA is 4 or 5. RTS and RTL are 6.
- JSR (addr,X): the order of pushes and the pointer read is approximated.
- JSL: 8 cycles. JSR abs: 6 cycles.

## Milestone 3b-bindings: exposing step() to Python

- **`map_err` changes the error type.** `Machine::step` returns `Result<(), Unimplemented>`. `map_err` turns that into a `PyErr` so PyO3 can raise it as a Python `NotImplementedError`. The core never learns about Python.
- **`?` returns early.** In `step`, `?` returns the Python error if the core failed. Otherwise execution continues to the cycle count.
- **Test ROMs with a reset vector.** The Python tests write code at `$00:8000` and point the reset vector at it. The CPU then starts in a known state without any setup calls.

## Milestone 3c: logic, compare, shifts, bit tests

- **Rust's `&` binds tighter than `==`.** In C, `x & 1 == 0` parses as `x & (1 == 0)`, which is a classic bug. In Rust, `x & 1 == 0` parses as `(x & 1) == 0`, but the parentheses are still worth writing so the next reader does not have to remember the rule.
- **Inherent method names must be unique across `impl` blocks.** Two modules can each write `impl Machine`, but a repeated method name is error E0592. The helpers were named `a_bits` and `put_a` to avoid clashing with `ops.rs`.
- **Function pointers take non-capturing closures.** `fn(u16, u16) -> u16` accepts `|a: u16, b: u16| a & b`. The closure cannot capture local state, so the operation stays a plain value.
- **Derive `PartialEq` to compare enums.** `mode != Mode::Immediate` needs `PartialEq` on `Mode`, which the enum derives.
- **Shifts compute the carry before writing it.** `shift_value` saves `old_carry` first. ROL and ROR read the old carry, while C is overwritten with the bit shifted out.
- **`set_nz` now exists in three files** (`ops.rs`, `stack.rs`, `logic.rs`). Merge them into one helper in the next cleanup milestone.

## 3d: BRK, COP, RTI, WAI, STP, NMI/IRQ
- `pub(super)` makes a method visible to the parent module (`instructions`) and to nothing else. The `step` loop calls `take_pending_interrupt`, `brk`, `wai`, and the other operations through it.
- `let [lo, hi] = value.to_le_bytes();` destructures a fixed-size array into two bindings.
- `if` and `match` are expressions. `p = if software { p | BREAK_BIT } else { p & !BREAK_BIT };` sets the bit or clears it with one line.
- `on_event` matches every `EventKind` variant with no `_` arm. Adding a variant later produces a compile error at this match, so nothing is silently ignored.
- Interrupt state (`waiting`, `stopped`, `nmi_pending`, `irq_pending`) is plain `bool` fields in `Cpu`. Save states therefore capture a mid-WAI machine, and the state stays deterministic.
- `Cpu::load` parses into locals and assigns at the end, so a failed read leaves the struct unchanged.
- Tests that need I clear must set `flag_i = false` explicitly. `Registers::power_on` sets I, so a test that forgets it sees masked IRQs.
- ASSUMPTION: a hardware interrupt entry costs two internal cycles, then its pushes and vector read. Native: 8 accesses (64 master cycles). Emulation: 7 (56).
- ASSUMPTION: BRK and COP cost 8 accesses native (64) and 7 emulation (56), including the signature fetch.
- ASSUMPTION: WAI and STP each cost two internal cycles. A halted processor idles one internal cycle per step.
- ASSUMPTION: IRQ is latched, not level-triggered. It stays pending until taken. Level behaviour comes with real IRQ sources.
- ASSUMPTION: WAI wakes on any latched NMI or IRQ, even a masked IRQ. A masked IRQ stays latched until I is cleared.
- ASSUMPTION: every interrupt entry clears D and sets PB to 0. Pushes the B bit in emulation mode for BRK and COP only.
- Vectors are from memory of the datasheet. Verify before milestone 4.
- COP moved out of the unimplemented-opcode examples. WDM ($42) is the new example.

## Milestone 4b: cartridge SRAM

- **Enum variants that carry data.** `Region::Sram(u32)` holds the computed
  offset inside the variant. A `match` pulls it out with
  `Region::Sram(offset) => ...`. One value now answers both "where does this
  address go" and "which byte within it".
- **Listing every variant instead of `_`.** In `on_event`, the arm
  `ScanlineStart | Hblank | Vblank => {}` means that adding a new `EventKind`
  stops the build with E0004 until someone decides what it should do. A `_` arm
  would swallow the new variant silently.
- **`Option::map` with a closure.** The closure runs only when the value is
  `Some`. It can read `self` because it borrows it just for the call.
- **`map_or(default, f)`.** `parse_lorom(&self.rom).map_or(0, |h| h.sram_size_bytes)`
  means "if there is no valid header, use 0; otherwise apply the closure". It
  is shorter than writing out the `match`.
- **`as` binds tighter than `%`.** `x as usize % n` is read as
  `(x as usize) % n`. Use parentheses when the intent could be misread.
- **`copy_from_slice` panics on a length mismatch.** `parse_state` therefore
  checks the SRAM length first and returns `BadValue`. `commit_state` then
  copies only after every check has passed. A panic in the middle of a load
  would leave a half-loaded machine, so the two-phase pattern (check everything,
  then change anything) matters here.
- **`clippy::useless_vec`.** Clippy warns when a `vec![...]` is allocated only
  to be borrowed as a slice. For a fixed size, an array literal `[...]` does the
  same job without the heap allocation.
- **`Result::expect` needs `Debug`.** On a failed `expect`, Rust prints the
  error, so the error type must implement `Debug`. `StateError` derives it for
  this reason.
- **Frontend contract.** `load_rom` zeroes SRAM. The frontend must call
  `load_sram` with the `.srm` bytes after loading a ROM, and it should check
  the length, because `load_sram` rejects a mismatch.

## Milestone 5a: system register rules

- **Constants in patterns.** `NMITIMEN => ...` matches the constant because it is
  declared `const` with an uppercase name. If the name were lowercase
  (`nmitimen =>`), the pattern would bind a new variable that matches every
  address, and the arm would silently catch everything.
- **`#[must_use]` on a return type.** The compiler warns when a `Requests` is
  dropped. A forgotten NMI request therefore shows up at build time. `let _ =`
  says "I know, I'm discarding this".
- **`?` as an early exit.** `let value = self.peek(addr)?;` returns `None` before
  any side effect runs, so `read` can clear a flag only for addresses it actually
  answers.
- **`get_mut` instead of indexing.** `if let Some(slot) = self.buttons.get_mut(pad)`
  checks the bounds and does not panic. Indexing would panic on a bad pad number.
- **Struct literals run in source order.** `parse` reads the fields in the same
  order `save` wrote them. The byte order is the file format, so reordering
  fields is a format change and needs a `STATE_VERSION` bump.
- **Operator precedence.** In Rust, `&` binds tighter than `==`, which is the
  opposite of C. Parentheses still help the reader, so `(addr & 1) == 0` is
  written out.
- **`[u16; 4]` derives `Default`.** Arrays up to length 32 implement `Default`
  when their element does, so `SysRegs` can derive it.


## Milestone 5: system registers and frame events

- **Timing from the event's own time.** `on_scanline_start(at)` derives the line
  from `at`, the time the event was scheduled for, not from the clock. The clock
  can be past `at` when an access crosses the event, so the clock would give the
  wrong line. Deriving it from `at` also means no line counter is saved in states.
- **`div_ceil`** rounds up to the next multiple. `start_video` uses it to start
  the frame clock on a line boundary.
- **`Option::filter`** keeps a value only when a condition holds. It returns
  `None` otherwise, so the `if let` body runs only for useful dots.
- **`std::mem::take`** returns the current value and leaves `Default` behind.
  `take_requests` uses it to drain the pending interrupt requests in one step.
- **Field privacy follows modules.** A private field is visible to its own module
  and that module's children. `apply_requests` lives in `cpu/access.rs` because
  that file sits under `cpu/`, so it can touch the CPU's interrupt fields.
  `frame.rs` cannot, so its tests check the register flags instead.
- **`u64::from(u16)`** widens a value without `as`. Widening is lossless, so the
  conversion can't silently truncate.
- **Two-phase load extended.** The `SREG` chunk is parsed in phase 1 and assigned
  in phase 2 with the other components. A failure in any chunk leaves the machine unchanged.
- **Handlers shared by two paths.** `idle` and the CPU path both call `on_event`.
  One place defines what an event does, so the two paths cannot drift apart.

ASSUMPTION items (also marked in code):
- 1364 master clocks per line, 262 lines per frame (no short or long lines).
- V-blank from line 225; H-blank from dot 274; line 0 clears the V-blank flags.
- A timer IRQ asserts at the compare dot. V-only timers match at dot 0.

Known gaps:
- Acknowledging TIMEUP ($4211) clears the flag, but a latched `cpu.irq_pending`
  stays set. The CPU still takes the IRQ. Fix when IRQ becomes level-triggered.
- The H-compare value is read when each line starts. Changing HTIME mid-line may
  miss that line's match.
- `start_video` must be called by the frontend after `load_rom`. Nothing starts
  the frame clock by itself.

## Milestone 5c: run_until

- **`?` on a `Result`** returns early with the error. `run_until` uses it so an
  unimplemented opcode stops the run and reports its address.
- **Absolute targets.** `run_until` compares against the clock, not against a
  count of cycles to run. A caller that passes `frame_start + FRAME_CLOCKS`
  does not accumulate overshoot from earlier calls.
- **`debug_assert!`** checks an invariant only in debug builds. Here it catches
  a `step` that does not advance the clock, which would otherwise loop forever.
- **Why the loop lives in Rust.** One Python-to-Rust call per frame, instead of
  one per instruction, keeps the frame loop fast enough for real speed.
## Milestone 5c: MEMSEL ($420D) and set_buttons

### MEMSEL gates FastROM timing
- The header's FastROM bit says the cartridge can run fast. MEMSEL bit 0 is the game's own choice to use it. Both must be set.
- The bus enforces this in its cost calculation, not the CPU, so every access path (opcodes now, DMA later) follows the same rule.
- `self.fast_rom && self.sysregs.memsel()` uses `&&`, which short-circuits. MEMSEL is read only when the header is fast.
- MEMSEL is write-only. Reading $420D returns open bus, so `peek` answers `None` for it.
- `Requests` is `#[must_use]`, so a write must be used or deliberately discarded with `let _ =`.
- `load_rom` replaces `SysRegs` with `SysRegs::default()`, which clears MEMSEL. The fully qualified path `crate::sysregs::SysRegs` avoids adding an import.
- `STATE_VERSION` 7: the SREG chunk gained one byte, so older saves are rejected with `UnsupportedVersion(6)`.

### set_buttons
- `SysRegs::set_buttons` writes through `get_mut(pad)`, which returns `Option`. That makes an out-of-range pad a no-op instead of a panic.
- `Machine::set_buttons` returns `false` for pad 4 or higher. The Python binding turns that into `ValueError`, so the error reaches the frontend with a clear message.

### ASSUMPTIONs (5c)
- A slow-header ROM ignores MEMSEL. Real hardware could run a slow-header cartridge fast and fail on slow chips.
- Banks $00–$7D stay slow even when MEMSEL is set.
- Reset (here, ROM load) clears MEMSEL. The register sheet gives power-on value 0.

## Milestone 5c: the header's FastROM bit reaches the bus

- A field that is parsed but never copied is a silent bug. `CartHeader.fast_rom` was correct, but `Bus::fast_rom` stayed `false` for every real ROM, so FastROM games ran at SlowROM speed. The bug was caught only because MEMSEL made the expected value depend on it.
- `load_rom` now reads the header once into `parsed`, then sets both `fast_rom` and the SRAM size from it.
- `Option::as_ref` borrows the parsed header, so `is_some_and` can read `fast_rom`. The later `map_or` takes ownership. This is the borrow-then-move pattern: borrow first, then consume.
- `Option::is_some_and` replaces `map_or(false, ...)`, which current clippy flags.
- Rust tests cover the fast header and a slow header. The slow test passes only because the fast test proves MEMSEL works. A test that cannot fail proves nothing.
- Cleanup, still open: `Bus::fast_rom` is `pub` only because tests set it by hand. Once the tests stop doing that, make it private so `load_rom` is the only way to set it.
- ASSUMPTION: a header that fails validation runs as SlowROM with no SRAM.

## Milestone 5c: headless frame loop

- `frontend/headless.py` runs the core one video frame at a time. Each frame is one `run_until` call with an absolute target: the previous target plus `FRAME_CLOCKS`.
- The target advances only after `run_until` succeeds. If an opcode is unimplemented, the error leaves the target where it was, so a retry does not skip time.
- Overshoot: the last instruction can finish past the target. The next target comes from the previous target, not from the clock, so overshoot does not accumulate. ASSUMPTION: overshoot stays under 100 master clocks. The test checks this bound, but the value is a guess, not a measurement. If the test flakes, revisit the bound.
- `LINE_CLOCKS` (1364) and `FRAME_CLOCKS` (357,368) are copied into Python from `core/src/frame.rs`. ASSUMPTION: the copies match. Later, export them from the bindings instead of copying.
- The tests use a 32 KB NOP ROM with a `JMP $8000` loop, so frames run without hitting an unimplemented opcode. The one exception is the WDM test, which deliberately uses `$42`.
- The Python binding's write() goes through Machine::write, so a $420B write from Python runs DMA. tests/test_dma.py guards this path.


## Milestone 5c: headless frame loop

- The frame loop runs in Rust. Python calls `run_until` once per frame with an absolute target, so a frame is one call, not about 25,000 `step()` calls.
- The target advances only after a successful run. An unimplemented opcode therefore does not skip time.
- ASSUMPTION: the overshoot bound (under 100 clocks) is an estimate, not a measurement.
- ASSUMPTION: `LINE_CLOCKS` and `FRAME_CLOCKS` are copied into `frontend/headless.py` from `core/src/frame.rs`. Export them from the bindings later so they cannot drift.
- Concept: `debug_assert!` inside the `run_until` loop checks that every `step` advances the clock, so a stalled CPU fails loudly in debug builds.

## Milestone 6a: general DMA and the WRAM port

- `dma.rs` holds the registers and the byte planner. It never touches the bus or the clock.
- `$420B` runs transfers inside the write. The CPU is halted for the whole transfer.
- Each DMA byte is: charge 8 clocks, move the byte, then `service_events`. An H-blank IRQ can land between bytes.
- Chained starts (a `$420B` write made by a DMA byte) loop inside `run_pending_dma`. Recursion would grow the stack with each chain.
- `$2180–$2183` is the WRAM data port, visible to the CPU.
- `$420C` (HDMAEN) is stored only. No HDMA runs yet.
- The save chunk `DMA ` sits between `SREG` and `SCHD`. The BUS chunk gained the 17-bit WRAM port address. `STATE_VERSION` is 8.
- The Python `write()` goes through `Machine::write`, so a `$420B` write from Python runs DMA. `tests/test_dma.py` guards this path.
- ASSUMPTION: 8 master clocks per DMA byte, whatever the ROM speed.
- ASSUMPTION: 8 clocks of setup per channel.
- ASSUMPTION: channel registers are written back at the end of each channel, not after each byte.
- ASSUMPTION: `$2181–$2183` read as open bus. Reset clears the port address.
- Concepts: `impl Iterator` as a return type (`channels_in`) lets the caller loop without building a list. Returning `Option<(usize, u8)>` from `decode` makes "not a DMA register" a value, not a panic.
- Not modelled: DMA into `$2100–$213F` and `$2140–$2143` (writes are accepted but do nothing until those exist), the H-blank HDMA pause, and mid-transfer reads of DMA registers.

## Milestone 7a: PPU register file and video memory ports

- `ppu/mod.rs` holds the registers and the address rules. `ppu/memory.rs` holds the bytes. Neither touches the bus or the scheduler.
- Write-only registers ($2100–$2133) are stored as the last value written. Logic registers read their state from fields, not from the raw copy.
- VRAM: 64 KB, 15-bit word address. VMAIN bits 1–0 choose the step (1, 32, or 128). Bit 7 chooses whether the step happens after the `$2118` write or the `$2119` write.
- CGRAM: 256 colours written as a pair (low byte, then high byte with bit 7 masked). The index wraps after colour 255.
- OAM: 544 bytes, byte-addressed. The low table commits a pair when the odd byte is written. The high table is written directly.
- Multiply: the 16-bit M7A and the 8-bit M7B give a signed 24-bit product, read from $2134–$2136.
- Concepts: `pub(super)` limits a method to the parent module. `Option::take()` moves the pending byte out and leaves `None`. `to_le_bytes` and `from_le_bytes` split and join multi-byte values. `RangeInclusive::contains` replaces two comparisons.
- ASSUMPTION: VMAIN bit 7 = 0 means step after the low write.
- ASSUMPTION: VMAIN bits 3–2 (address remapping) are ignored.
- ASSUMPTION: OAM byte addresses wrap at $220. OAMADDH bit 7 (priority rotation) is ignored.
- ASSUMPTION: CGDATAREAD returns bit 7 of the high byte as 0, not open bus.
- ASSUMPTION: INIDISP powers on as $80 (forced blank).
- Not modelled yet: the OAM and VRAM write windows (the sheet allows OAM writes only in V-blank or forced blank, and writes are accepted now), VRAM reads ($2139/$213A), the $2137 latch, $213C–$213F, BG scroll combining, and the write-twice behaviour of mode 7 C/D/X/Y.
## Milestone 7b: PPU on the bus and in DMA
- `$2100–$213F` is routed to `Ppu` through match-guard arms in the bus. CPU reads, CPU writes, peeks, and DMA B-bus accesses all use the same routing, so DMA into `$2118` and a CPU write to `$2118` have the same effect.
- Write-only registers read as open bus.
- The `PPU ` chunk sits between `DMA ` and `SCHD`. Phase 1 parses it; phase 2 commits it. `STATE_VERSION` is 9.
- `vram()`, `cgram()`, and `oam()` return copies as bytes. They exist for tests and debugging, not the hot path.
- ASSUMPTION: B-bus writes to PPU registers take effect immediately. The forced-blank and V-blank write windows arrive in 7c.
- ASSUMPTION: DMA still costs 8 clocks per byte, as in 6a, whatever the destination.
- Concepts: a match guard (`_ if cond =>`) selects an arm by a condition instead of a fixed pattern. Ownership of a register range stays inside the PPU module. `Bus` holds `Ppu` as a field, so save and load use the same two phases as every other component.
- Not modelled yet: the OAM and VRAM write windows (7c), `$2137`, `$2139/$213A` reads, `$213C–$213F`, HDMA into PPU registers, and DMA into the APU ports `$2140–$2143`.
- Concept: an associated function has no `self` and is called as `Type::name(args)`. A method takes `&self` and is called as `value.name(args)`. `Ppu::owns` checks only the address, so it is an associated function.

## Milestone 7c: background renderer

BG mode 1 is drawn into a 256 x 224 framebuffer of BGR555 words, one line at a
time, at each line's scanline start. The PPU also gets scroll write-twice
latches, a V-blank/forced-blank gate for VRAM and OAM, and `get_framebuffer()`
returns the picture as bytes. Other modes draw the backdrop only.

### Concepts

- **Copy out, then borrow mutably.** `render_line` takes `&mut self` because it
  writes the framebuffer. It first reads every register and VRAM value into
  local copies. `Layer` derives `Copy`, so the three layers are plain values.
  Only then does it borrow `self.fb` mutably. A helper method like
  `self.mode1_layers()` borrows all of `self`, so it must finish before the
  framebuffer is borrowed. Copying the results into locals makes that order
  obvious.
- **`Option` for transparency.** `Layer::sample` returns `Option<(u8, bool)>`.
  `None` means the layer is transparent at that pixel. `Some` carries the colour
  index and the tile's priority bit. The compiler forces every caller to handle
  `None`.
- **Tables as data.** `ORDER_NORMAL` and `ORDER_BG3_TOP` are constant arrays of
  `(layer, high_priority)` pairs. The front-to-back order is data, not nested
  `if`s, so it reads top to bottom.
- **`usize::from` instead of `as`.** `usize::from(line)` can only widen, so it
  cannot silently truncate. `as` can.
- **`debug_assert!` versus `if`.** `render_line` trusts its caller and checks
  `line < FB_HEIGHT` with `debug_assert!`, which costs nothing in release builds.
  The frame code checks with a plain `if`, which always runs.
- **Comparing large structs.** `Ppu` derives `PartialEq`, and that now includes
  the 114,688-byte framebuffer. Tests compare fields, not whole `Ppu` values.
- **Clippy and helpers.** `chunks_exact_mut` triggered a lint on the pixel-pair
  loop. A small `put_pixel` helper fixed it without `#[allow]`.

### Lessons

- A test that expects one layer to win must check the priority bit on every
  tile involved, not only the layer order. The first BG3 test failed because its
  BG3 tile had no priority bit. The renderer was correct, and the test was wrong.
- Several layout constants in part 1 were wrong when written from memory. Each
  one is listed below and stays ASSUMPTION until checked against a second source.

### ASSUMPTION list (7c)

1. BGMODE bit 3 (`0x08`) puts BG3 on top.
2. BGMODE bits 4 to 7 (`0x10`, `0x20`, `0x40`, `0x80`) select 16 x 16 tiles for BG1 to BG4.
3. BGnSC bits 7 to 2 give the tilemap base in 2 KB steps: `(value & 0xFC) << 9`.
4. BGnSC bit 0 makes the map 2 tiles wide, and bit 1 makes it 2 tiles tall.
5. BGnNBA nibble x 8 KB: `nibble << 13`.
6. Tilemap entry: bits 9 to 0 tile, 12 to 10 palette, 13 priority, 14 horizontal flip, 15 vertical flip.
7. 4bpp tile: planes 0 and 1 in the first 16 bytes, planes 2 and 3 in the next 16. Each row is one word per plane pair.
8. 2bpp tile: 16 bytes, one word per row.
9. Palette index: `(palette << bpp) | colour`.
10. Mode 1 front-to-back order, with BG3 on top: BG3 high, BG1 high, BG2 high, BG1 low, BG2 low, BG3 low. Without BG3 on top: BG1 high, BG2 high, BG3 high, BG1 low, BG2 low, BG3 low.
11. Brightness is `channel x level / 15` with integer division. Hardware rounding may differ.
12. Forced blank (INIDISP bit 7) outputs black.
13. VRAM and OAM writes are refused unless in V-blank or forced blank. The register sheet states this for OAM. Applying it to VRAM is an assumption.
14. A line is drawn from the state at its ScanlineStart. A mid-line write shows on the next line. Hardware may latch differently.
15. Framebuffer rows are lines 0 to 223. Line 224 is not drawn. V-blank starts at line 225.
16. Scroll registers are 10 bits: low byte, then high byte with bits 1 and 0 only. Each register has its own latch.
17. The framebuffer is not saved in a state. It is redrawn every line.

### Results

- Rust: 243 passed (242 plus `visible_lines_draw_and_vblank_opens_video_writes`).
- Pytest: 66 passed (61 plus 5 in `tests/test_render.py`).


## Milestone 6b: HDMA

HDMA reads a table in memory and moves a few bytes on each visible line. Line 0
is set up at its scanline start. Lines 1 to 223 are set up at the H-blank of the
line before. The table pointers restart at each frame's line 0, and a zero
header ends a channel for the rest of the frame.

### Concepts

- **Pure decisions, impure driver.** `hdma_line` and `start_block` take numbers
  and return enums. They have no bus and no clock, so dma.rs tests them without
  a machine. hdma.rs does the bus work and charges the clock.
- **`?` on `Option`.** `start_block(header)?` returns `None` from the function
  when the header is zero. This is the same as an early `return None`, shorter.
- **`bool::then`.** `(cond).then(|| value)` gives `Some(value)` when the
  condition holds. The closure runs only then, so `header - 1` is never computed
  for a zero header.
- **Copy out, change, write back.** `Channel` derives `Copy`. hdma.rs copies it
  out of `self.bus.dma`, edits the copy, and writes it back. A `&mut` into
  `self.bus` would conflict with the `&mut self` calls made while editing.
- **Typed shifts.** `1u8 << index` fixes the type. `1 << index` takes its type
  from context, which is harder to read.
- **Precedence.** In Rust, `&` binds tighter than `==`, so `a & b == 0` means
  `(a & b) == 0`. This differs from C. Parentheses make it obvious either way.
- **Nested event loops are dangerous.** `idle` saves its target at the start and
  writes it back at the end. A handler that calls `idle` inside another `idle`
  erases its own time, and it can fire events out of order. The fix: a handler
  calls `charge` (move the clock, fire nothing), and `idle` keeps the larger of
  the clock and its target.
- **`max` instead of assignment.** `self.bus.clock = self.bus.clock.max(target)`
  keeps time that a handler added. A plain assignment would overwrite it.

### Lessons

- The first plan used a `hdma_done` mask, which would have let a channel
  enabled mid-frame run with stale table state. One `hdma_running` mask set at
  line 0 fixes it.
- My first claim that re-entrancy was safe was wrong. The H-blank cost can be
  up to 512 clocks, but only 268 clocks separate dot 274 from the next line.
  A nested scanline start could draw a half-updated frame.
- A test can miss a timing bug when its cost is below the window that exposes
  it. The regression test above uses a cost that crosses the boundary.
- A test that checks only data written to WRAM does not catch clock errors.
  Check the clock as well when timing matters.

### ASSUMPTION list (6b)

1. `HDMA_CHANNEL_CLOCKS = 8` per running channel per line. Check against the
   register sheet's HDMA timing section.
2. Each HDMA byte (header, pointer, or data) costs `BYTE_CLOCKS` (8).
3. HDMA is always A-bus to B-bus. The direction bit is ignored.
4. Line 0 transfers at its scanline start. Lines 1 to 223 transfer at the
   H-blank of the line before. Hardware may run line 0's setup in the previous
   frame.
5. Init at line 0 copies `A1Tx` into the table pointer. The pointer wraps at 16
   bits inside `A1Bx`.
6. Direct mode: data bytes follow the header. A repeat block reads new data on
   every line, so the table pointer advances once per line.
7. Indirect mode: the header is followed by a 16-bit pointer in `DASx`, in bank
   `DASBx`. The pointer is read once per block. Data is read through it and the
   pointer advances per byte.
8. Header bits 6 to 0 are the line count. Bit 7 is repeat. A zero count ends the
   channel for the frame, and the terminator byte is read from the table.
9. A channel disabled and re-enabled mid-frame resumes where it stopped. A
   channel enabled mid-frame waits for the next frame's line 0.
10. HDMA runs on lines 0 to 223 only. It does not run during V-blank.
11. HDMA runs regardless of forced blank.
12. HDMA cost is charged without firing events. Events due during a burst fire
   right after it, up to about 512 clocks late in the worst case (8 channels,
   indirect mode, 4 bytes per channel). Real hardware halts the CPU during HDMA
   and delays interrupt handling in the same way, but the exact delay is
   unverified.
13. HDMA is not interrupted by general DMA, and general DMA does not run inside
   HDMA. HDMA can only write B-bus $2100-$21FF, which cannot reach `$420B`, so
   nothing can start a DMA from inside an HDMA event.
14. HDMA writes to VRAM and OAM follow the same write gate as CPU writes.

### Results

- Rust: 252 passed (251 plus `hdma_time_is_not_lost_when_it_outruns_an_enclosing_idle`).
- Pytest: 68 passed, unchanged.

## Milestone 6b follow-up: worst-case HDMA frame test

Eight channels, each indirect, mode 4, one-line blocks. Every line reads a header, a 16-bit pointer and four data bytes on every channel: 8 x 64 = 512 clocks per H-blank, the worst case the model allows. That burst can run about 244 clocks past the next line's start.

The test proves each visible line shows its own table entry, on two frames, and that the table restarts and re-reads. A bug that renders a line before its HDMA, or that fails to restart the table, changes the picture.

It does not prove the burst overlaps the next line's start. Python cannot see the clock inside a burst. hdma_time_is_not_lost_when_it_outruns_an_enclosing_idle covers that.

Channel 7 alternates full brightness and black on consecutive lines, so a one-line lag is visible without depending on the brightness rounding rule.

ASSUMPTION: line N of frame F starts at clock F x 357,368 + N x 1364.
ASSUMPTION: writes to write-only registers $2130-$2133 from channels 0-6 are harmless. The mode 1 renderer does not read them.

## Milestone 6b fix: start_video is idempotent

start_video scheduled the frame clock's first event without checking whether a
clock was already running. Two calls gave two chains, and each line ran twice.
The fix asks the scheduler whether a ScanlineStart is already pending. Lesson: a
function that starts a repeating process must check that the process is not
already running, because callers can invoke it more than once.


## Milestone A1: APU skeleton (ports, RAM, clock accumulator)

The APU has no instructions yet. It has four things: the two port latch
directions, 64 KB of audio RAM, the $F0-$FF page, and a clock accumulator.

Rust concepts:
- Integer accumulator for the clock. Floats would make the result depend on
  rounding and call order. With integers, the total depends only on the master
  time, and a test checks that splitting the catch-up gives the same result.
- Range patterns in `match` (`SPC_PORT_FIRST..=SPC_PORT_LAST`) with `const`
  names. Constants work as pattern bounds, so the address map reads like the
  datasheet.
- Arrays longer than 32 elements do not implement `Default`, so `[u8; 128]` is
  built with `[0; DSP_REGS]` in a constructor.
- `new()` with no arguments needs a matching `Default` impl. Clippy requires it
  (`new_without_default`), so `impl Default for Apu` calls `new()`.
- `let index = self.dsp_index(); self.dsp_regs[index] = value;` splits a
  method call from the write, so the borrow checker sees one borrow at a time.

ASSUMPTIONS (A1):
- SPC700 clock 1.024 MHz from a 24.576 MHz crystal /24; master 945/44 MHz; ratio 5632/118125.
- Power-on: ports and $F0-$FF storage read zero.
- $F0-$FF bytes other than ports and DSP path are placeholders.
- DSP address bit 7 ignored.
- $FFC0-$FFFF is RAM until the IPL is mapped (A3).
- Port writes take effect immediately.
- SPC clock catches up at CPU port access and at each scanline start.

## Milestone A2a: SPC700 registers, addressing, loads/stores, stack, PSW ops

Rust concepts:
- Trait object `&mut dyn SpcBus`: the core owns no memory, so memory is passed to each call. A trait object runs the same code against the real APU and a test RAM without generics.
- Reborrowing: passing `bus` (already a `&mut`) into another call borrows it for that call only, so the caller can still use `bus` afterwards.
- `u16::from_le_bytes` and `to_le_bytes`: the SPC700 stores words low byte first, and these make that explicit. `let [lo, hi] = value.to_le_bytes();` destructures the array.
- `wrapping_add`: direct-page arithmetic wraps at 8 bits, absolute indexing at 16. Each addressing helper picks the width its mode needs.
- `match` as an expression: each arm returns its cycle count. The fallback arm uses `return Err(...)` to leave the function early.
- `#[derive(Default)]` instead of `new()`: all-zero registers are a valid power-on state, and clippy's `new_without_default` lint is avoided.

Sourced from the SPC700 reference (not assumptions): every opcode byte, cycle count, and PSW bit in this slice; the $F0–$FF map; the reset vector at $FFFE.

ASSUMPTIONS:
1. A direct-page pointer's high byte wraps inside the page (`dp_word`).
2. `reset` zeroes all registers, then loads PC from $FFFE/$FFFF. The reference gives no power-on register values.
3. The reset cycle cost is not modelled; the reference lists it as "?".

Known gaps, logged for later slices:
- Stores do not perform the dummy read the reference describes. It matters only for read-clear ports $FD–$FF. Deferred to A2d.
- $F1 (CONTROL) is not implemented: no latch clears and no IPL mapping. Deferred to A2d and A3.
- $F0 (TEST) and $F1 power on at zero; they should be $0A and $B0. Deferred to A2d.
- $FA–$FC and $FD–$FF are stored raw. Deferred to A2d.
- DSP writes to $80–$FF should be ignored as read-only mirrors; A1 writes to `addr & 0x7F`. Deferred to A4.
## Milestone A2b: SPC700 ALU, shifts, 16-bit ops, MUL/DIV, BCD adjust, TSET1/TCLR1, and the Apu wiring

Rust concepts:
- Child modules and privacy. `spc700/alu.rs` is a child of `spc700`, so it can call the parent's private helpers. `pub(super)` on `alu_family` keeps it visible to `spc700` only.
- Enums as dispatch. `Op` and `Unary` replace repeated match arms. `from_base` returns `Option`, and `?` turns "not my opcode" into an early `None`.
- Two-phase borrows. `self.alu(Op::Cmp, self.x, v)` reads `self.x` before the mutable call starts.
- `std::mem::take`. Moves the CPU out of `Apu` so it can run with `Apu` as its bus. Rust forbids borrowing `self.cpu` and `self` mutably at once, and this is the standard way around it.
- Trait objects. `&mut dyn SpcBus` lets the CPU run against `Apu` without naming it, and lets tests use a flat RAM instead.
- `overflowing_add` and `overflowing_sub` return the wrapped value and the carry or borrow, so 16-bit flags need no wider type.
- `u8::from(bool)` turns a flag into 0 or 1 for carry arithmetic. `bool::then_some` makes an optional value from a condition.
- `rotate_left(4)` on a `u8` swaps the nibbles, which is XCN.
- Range checks. `(a..b).contains(&x)` replaces `x >= a && x < b`, because clippy's `manual_range_contains` rejects the two-comparison form under `-D warnings`.

Design:
- `catch_up` runs whole instructions until the SPC reaches the time it is owed. The last instruction can overshoot by up to 11 cycles. The overshoot is kept, so the next catch-up runs less.
- An unimplemented opcode halts the SPC700. The fault is recorded and exposed through `apu_spc_fault()`. Time keeps passing while halted, and no instruction runs.
- `spc_cycles()` counts advanced cycles, including halted time. It replaces the earlier meaning, which was the owed time.
- The SPC700 starts at $0000 and runs NOPs until A3 maps the boot routine.
- The APU chunk now holds the SPC registers, `ran`, and the fault. `STATE_VERSION` is 13.

ASSUMPTIONS (listed here and marked in code):
1. DAA uses the standard BCD adjust steps. The reference gives the flag effects only.
2. DAS uses the standard BCD adjust steps. H = 1 means no borrow, as for SBC.
3. DIV: H = (Y & 15) >= (X & 15). Not in the reference.
4. DIV with X <= Y < 2X: the quotient is truncated to 8 bits. Not in the reference.
5. DIV with Y >= 2X: the overflow formula (`255 - t / (256 - X)`, `X + t % (256 - X)` with `t = YA - 512X`) comes from memory of a public description.
6. DIV: V = (Y >= X). Not in the reference.
7. SUBW: H = no borrow out of bit 11, mirroring ADDW's rule from the reference.
8. The reset vector at $FFFE reads zeroed ARAM until A3, so the SPC700 starts at $0000.
9. The overshoot bound of 11 cycles relies on DIV at 12 being the longest opcode in the reference tables.
10. ADC, SBC, ADDW, and SUBW set V with the standard two's-complement rule. This is derived, not taken from the reference.

Known gaps (for later slices):
- A2c: SLEEP and STOP, all 1-bit operations, branches, CBNE and DBNZ, JMP, CALL, PCALL, TCALL, RET, RETI, BRK.
- A2d: $F0 and $F1 behaviour, timers, $F4–$F7 read-clear, dummy reads on stores, $F8–$FF raw storage.
- The FlatRam test helper is duplicated in `spc700.rs` and `alu.rs`. Merge later.
- The DIV, DAA, and DAS tests check the assumed behaviour above. They guard against regressions, not against a mismatch with hardware.

## Milestone A2c: 1-bit ops, branches, CBNE/DBNZ, jumps and calls, BRK, SLEEP and STOP

Concepts this slice used:
- Splitting one large `match` across files. `control_family` is `pub(super)` and returns `Option<u8>`. `None` means "not mine", so the caller can try the next family.
- `Option::or_else` for fall-through. In `step`, `self.alu_family(...)` returns a plain `Option<u8>`, so its borrow of `self` has ended before `or_else` takes a closure that borrows `self` again.
- Closures as function pointers. `combine: fn(bool, bool) -> bool` accepts the non-capturing closures `|c, m| c | m`. Captures would not be allowed.
- Match guards that bind a value: `op if (op & 0x0F) == 0x01` names the opcode and tests its low nibble, which covers all sixteen TCALLs.
- Two-phase borrows: `self.branch(bus, !self.flag(FLAG_N), 2)` compiles because the argument reads `self` before the mutable borrow for the call is activated.
- `wrapping_add_signed` on `u16` takes an `i16`. The relative offset is read as `i8` with `as`, which keeps the bits, then widened with `i16::from`.
- Array destructuring: `let [lo, hi] = value.to_le_bytes();`.
- `return None` from inside a nested `match` arm, so the outer `let cycles = match ...` never sees an invalid value.
- `std::mem::take` again, now also to check `cpu.halted` after the loop without borrowing `self` twice.

ASSUMPTIONs added in A2c (each marked in code):
1. Relative branch offsets are added to the address of the next instruction.
2. Direct-page bit operands (aa.b) use the P-aware direct page, like other direct-page operands.
3. CBNE, DBNZ, BBS, BBC, CLR1, SET1, NOT1, MOV1 bit,C, JMP, CALL, PCALL, TCALL, RET and BRA leave the flags unchanged. RETI restores PSW from the stack.
4. OR1, AND1, EOR1 and MOV1 C,bit change only C. The flag column in the 1-bit section of the reference was not checked.
5. The absolute bit form aaa.b uses address `aa | ((ba & 0x1F) << 8)` and bit `ba >> 5`.
6. SLEEP and STOP cost HALT_CYCLES (2) on their own step. The reference gives no cycle count for them.
7. The halted state is cleared only by reset. The SNES APU has no interrupt sources, so nothing else wakes it.
8. Halted time passes without running instructions. `catch_up` sets `ran` to the owed time.
9. TCALL n pushes the return address and jumps through the word at $FFDE - 2n.
10. BRK pushes PC, then PSW, sets B, clears I, and jumps through $FFDE. Cost 8.
11. RETI pops PSW, then PC. Cost 6.
12. Taken branches cost 2 more than untaken, from the reference's "untaken/taken" notation.

Known gaps and cleanup:
- The fault path cannot be reached from emulation. `apu_spc_fault()` returns None in practice. Candidates for removal in a cleanup commit: the `Unimplemented` result on `step`, the `fault` field, and the binding.
- The `FlatRam` test helper is now duplicated in `spc700.rs`, `alu.rs`, and `control.rs`. Merge into one shared test module later.
- The 1-bit flag column (ASSUMPTION 4) needs a check against a source.
- The 40/13/23/2 split of the 78 opcodes is from my own count, not a counted run. The total 78 comes from 256 minus the 178 done in A2b.
- Next: A2d, the $F0-$FF I/O page (TEST, CONTROL, timers, counters, and the dummy reads on stores).

## Milestone A2d: $F0-$FF, timers, dummy reads

What changed:
- `apu/timers.rs` (new): three timers. Each has a divider (the raw $FA-$FC value), a stage counter, and a 4-bit output.
- `apu/mod.rs`: TEST ($F0) and CONTROL ($F1) stored with their reference power-on values; $F8-$F9 are plain storage; $FA-$FC are dividers; $FD-$FF are outputs. Timers tick as the SPC cycle count advances, including while halted. The APU chunk layout changed, so STATE_VERSION is 15.
- `apu/spc700.rs`: `store_rmw` reads the destination before writing, for the stores the reference marks read-modify-write.
- `alu.rs` and `control.rs` are unchanged: their writes already read their target first.

New Rust ideas:
- Two read paths for one port. `SpcBus::read` (used by the SPC700) can clear a timer output. The inherent `spc_read` (used by peeks) never does, so looking at a port cannot change emulated state.
- A free function that takes `&mut dyn SpcBus` instead of `&mut self`, used when a helper needs only the bus (`store_rmw`).
- `derive(Default)` gives divider 0, which the hardware reads as 256. The code computes the period in `period()` instead of treating zero as a plain value.
- `std::mem::take` on a `u8` returns the old value and leaves zero. That is exactly "a read clears the output".
- `iter_mut().zip(PERIODS.iter().copied())` pairs each timer with its period. An index loop would trip clippy's `needless_range_loop`.
- Range patterns over constants cover all of $F0-$FF; the `_` arm still means ARAM.

ASSUMPTIONs added in A2d (each marked in code):
1. TEST and CONTROL power on at $0A and $B0 (reference). TEST has no effect yet.
2. CONTROL bit 7 is stored and read back. The IPL mapping at $FFC0 waits for A3.
3. Writes to $F0-$FF do not reach the ARAM underneath them.
4. Reads of write-only ports ($F0, $F1, $FA-$FC) return the last value written.
5. Writes to $FD-$FF are ignored.
6. Timer periods are 128 SPC cycles (T0, T1) and 16 (T2), from the 8 kHz and 64 kHz rates at 1.024 MHz. The phase counts from SPC cycle 0.
7. A timer change made by an instruction takes effect when that instruction ends. A read inside an instruction sees the count from the previous boundary.
8. Enabling a timer restarts its stage count. Disabling it also clears its output.
9. A divider change takes effect at the next tick; the stage count is not reset.
10. Dummy reads: every listed store in `spc700.rs` reads its destination first, except MOV dp,dp (FA) and MOV (X)+,A (AF). MOVW (DA) reads only its low byte. The reference says "most" stores read first; the full list is an ASSUMPTION.
11. CONTROL bits 4 and 5 clear the CPU-to-SPC latches on each write with the bit set. They do not affect the timers or the output ports.

Known gaps after A2d:
- The OR rule for $F4-$F7 when the SPC writes during a CPU read is not modelled.
- TEST wait states are ignored. The reference says software should never change TEST.
- Timers advance once per instruction, not once per cycle. An instruction that reads a timer output sees the count from the previous boundary.
- A catch-up loops once per timer tick. For T2 that is about 1,064 iterations per frame. Fine now; watch it if a very long idle is ever run at once.

## A2f: SPC700 fault path removed

- The `Unimplemented` fault path is gone. `Spc700::step` returns `u8`, every opcode is handled by the ALU or control family, and the final match arm is `unreachable!`. Reaching it would mean the opcode table has a gap, not a runtime condition.
- `apu_spc_fault` is removed from the Python bindings and `tests/test_apu.py`.
- `STATE_VERSION` 15 to 16, because the fault field is no longer saved.
- SLEEP (EF) costs 3 cycles and STOP (FF) costs 2, from the instruction table. Both previously charged `HALT_CYCLES`.
- ASSUMPTION: a step taken while halted costs `HALT_CYCLES` (2). The instruction table gives no cost for that case. Halted time fills the remaining owed cycles, so the totals per catch-up are unchanged.
- ASSUMPTION carried forward: 13-bit bit-address encoding `aa | ((ba & 0x1F) << 8)`, with the bit number from `ba >> 5`.
- ASSUMPTION carried forward: DAA, DAS and DIV algorithms. No primary source was found.

Counts: 345 Rust, 77 pytest.

## A3: original IPL boot ROM

The IPL routine in `core/src/apu/ipl.rs` is our own code, written from the
boot protocol and the SPC700 instruction table. It is not Nintendo's routine,
and no bytes were copied from it. Each opcode byte was checked by hand against
the instruction table page.

Mapping: while $F1 bit 7 is set (power-on $B0), reads of $FFC0-$FFFF return
the IPL. Writes always go to ARAM, so clearing bit 7 exposes the RAM beneath.
The reset vector at $FFFE is read through the overlay, so the SPC700 starts at
$FFC0 after reset. This replaces the earlier ASSUMPTION that reset read zeroed
ARAM and started at $0000.

Size budget: the 64-byte window minus the 2-byte reset vector leaves 62 bytes
of code. The first layout needed 65 bytes, so three spec changes were made:
1. `mov y,#0` became `dec y`. This works only if the block flag is $01. ASSUMPTION.
2. `mov x,#0` became `mov x,a`. This relies on A being 0 on the entry path,
   which the entry test checks.
3. `clrv` was dropped from entry. The entry PSW is $02 only when V and H were
   clear before the jump. CLRP clears P and CLRC clears C. ASSUMPTION.

Protocol: the CPU waits for the signature ($AA on port 0, $BB on port 1), then
sends a kick byte. Each block sends a destination on ports 2-3, flag $01 on
port 1, and the kick on port 0. Each data byte is then sent on port 1 with its
index on port 0, and the routine echoes the index. The next kick is
`(last index + 2) | 1`, which can never equal a data index. Entry sends flag
$00, then the entry address, then the kick. The routine echoes the kick and
jumps through the pointer.

Tests: four unit tests in `ipl.rs` (reset vector, zero fill, block store with
entry registers, index wrap). Overlay tests in `mod.rs` cover reads and writes
with bit 7 set and cleared. `tests/test_apu.py` covers the CPU-side upload,
the index wrap, unmapping, the SLEEP halt, and a positive control that runs
the same program without SLEEP.

ASSUMPTIONs in this milestone:
- Block flag is $01 and `dec y` depends on it.
- Entry PSW is $02 when V and H were clear before the jump; V and H are
  inherited from game code otherwise.
- A and Y are 0 on the entry path (`mov x,a` depends on it).
- The zero fill covers $01-$EF and leaves $00 alone, so the first `movw $00,YA`
  overwrites $00-$01 by design.
- Hardware timing of the last-data acknowledge is not modelled. Real games may
  need IRQ/NMI off during upload; the emulator does not check this.

Carried from earlier milestones:
- 13-bit bit-address encoding for the 1-bit instructions (A2c).
- DAA, DAS and DIV algorithms (A2b).
- `MASTER_DENOMINATOR` 118,125 and `SPC_NUMERATOR` 5632 (A1).
- Known SPC700 gaps: the $F4-$F7 OR rule is not modelled; TEST wait states are
  ignored; timers advance per instruction.

## A4: S-DSP

Built: register file behind $F2/$F3 with $80–$FF read-only mirrors; eight
voices (BRR fetch, 4-point Gaussian interpolation, pitch, noise, envelope,
ENVX/OUTX/ENDX); the global counter; the noise generator; the echo unit (ring,
FIR, feedback); the main mix; a 32 kHz stereo output queue exposed as
`get_audio()` (planar little-endian i16).

Sources: Anomie's S-DSP documentation (rev 1212, with jwdonal's updates) for
BRR, the counter, envelope, mixing, echo and register layout. The envelope rate
table and the Gaussian construction were supplied by the user; the construction
reproduces the three published Gaussian taps (0, 58, 1305). The Gaussian table
is stored as a literal, generated once from that construction.

Tests: unit tests in each DSP module and in `dsp/mod.rs`; `tests/test_audio.py`
covers planar layout, draining, a keyed tone and save-state behaviour.

ASSUMPTIONs in this milestone:
- KON and KOFF are polled on even output samples counted from power-on. The
  reference's other poll phase (cycles 62 and 126) is not modelled. Writes
  between polls stay pending.
- Registers are snapshotted once per output sample. The 32-slot register-access
  cycles (VxVOL, VxSRCN, VxPITCH, ENDX, ENVX, OUTX, echo ESA/EDL/EFB/EVOL, FLG)
  are NOT modelled. Deferred. A write during a sample takes effect on the next.
- Noise updates before the voices in each sample. The counter ticks once per
  sample, after the voices.
- The DSP phase starts at SPC cycle 0 at power-on.
- KON while KOFF or FLG bit 7 is set: not implemented. The doc says no output.
- Voice: per-sample input snapshot; BRR group fetch is atomic; coincident
  KON/KOFF restarts the BRR reader and leaves the envelope in Release; cold-start
  ring and cursors are zero; KON preroll maps to samples #0–#6; the ring-to-index
  mapping (`head` is the oldest group; interpolation at `head + (index >> 12)`)
  is read from the doc.
- BRR: `clip15` is sign-preserving; arithmetic shifts round toward negative
  infinity.
- Envelope: GAIN-mode thresholds; linear and exponential steps use the clamped
  level as the base; Bent Increase uses the pre-clamp value (doc step 4); the
  Attack-to-Decay test fires for negative raw values. Stage transitions run in
  every mode (doc CRITICAL NOTE). The fastest attack reaches Decay after two
  samples.
- Volume: `(sample * VxVOL) >> 7`. The bus is clamped to 16 bits after each
  addition.
- Gaussian: `(v + 0.5) as i16` truncation is not round-to-nearest for negative
  values. The table has no negative entries.
- Echo: EFB and EVOL compute `(sample * vol) >> 7` and cast to 16 bits after the
  shift. The doc writes the EFB cast before the shift. The echo mix uses
  post-VxVOL voice samples. The ring index advances after the write, and the
  length is latched while the index is 0. Register-access cycles of ESA, EDL,
  EFB, EVOL and FLG bit 5 are not modelled.
- Output queue: 8192 frames. Overflow drops the oldest frame and counts it.
  The queue is I/O: it is not saved, and a loaded state starts empty.
- `Dsp` equality compares emulation state only and ignores the queue. Any new
  field of `Dsp` must be added to the manual `PartialEq`.

Carried from earlier milestones:
- DAA, DAS and DIV algorithms (A2b).
- 13-bit bit-address encoding for the 1-bit instructions (A2c).
- `MASTER_DENOMINATOR` 118,125 and `SPC_NUMERATOR` 5632 (A1).
- `STATE_VERSION` 17 (A4 format, committed in 6c3a4fe).

## F1: desktop frame loop

Scope: SDL display, SDL audio output and the frame loop. No keyboard input mapping and no saves yet.

What was built:
- `frontend/convert.py`: BGR555 to RGBA8888 (`expand_bgr555`) and planar to interleaved int16 (`planar_to_interleaved`). Pure NumPy, no SDL.
- `frontend/display.py`: one SDL2 window, one streaming ABGR8888 texture, nearest-neighbour scaling, no vsync.
- `frontend/audio.py`: one SDL2 queued-audio device, 32000 Hz, stereo, int16 LE, capped at 100 ms of queued audio.
- `frontend/app.py`: frame loop on `HeadlessRunner`. Each frame runs `run_frame`, presents the framebuffer and queues the audio. Escape or closing the window ends the loop.
- `desktop_platform/inputs.py`: button bit layout. Docstring corrected: `$4218` (JOY1L) is the low byte and `$4219` (JOY1H) the high byte.
- `pyproject.toml`: `frontend` extra with `pysdl2` and `pysdl2-dll`.

ASSUMPTION list:
- `MASTER_CLOCK_HZ = 21_477_272` is used only for wall-clock pacing. Not checked against a second source.
- Frame length is 262 x 1364 = 357,368 master clocks, inherited from `core/src/frame.rs`.
- Pacing resets the deadline when the loop falls more than 100 ms behind. It does not run fast to catch up.
- The audio queue is capped at 100 ms. A block that would exceed the cap is dropped and counted.
- Default window scale is 3. Scaling is nearest-neighbour and the renderer does not sync to vsync.
- Dependency floors `pysdl2>=0.9.16` and `pysdl2-dll>=2.28` are chosen, not verified.
- The SDL calls were written from memory of the pysdl2 API. The dummy-driver tests confirm the calls run. They do not check real timing or real output.
- Tests use SDL's `dummy` video and audio drivers. The synthetic test ROM (reset vector `$8000`, map-mode byte `$20`) is test-only.
- `run_until` may overshoot by up to 100 master clocks per frame (same bound as `test_headless.py`).

Verification at this commit: 435 Rust, 109 pytest. The pysdl2 import emits one `UserWarning` naming the SDL binaries loaded (pysdl2-dll 2.32.10). It is harmless.

## 3e: block moves (MVN $54, MVP $44)

- Each execution moves one byte. C holds the byte count minus one. PC stays on the opcode until C reaches $FFFF, so an interrupt can land between two bytes.
- X and Y step within their bank. In 8-bit index mode they wrap inside one byte, because `set_x` and `set_y` drop the high byte.
- DBR takes the destination bank only when the move finishes.
- Flags are not changed. ASSUMPTION until the table rows are checked.
- Tests: 7 unit tests in `block.rs`, and one binding test in `tests/test_block_move.py` that runs a synthetic ROM through `step()`.
- Not yet verified against the W65C816S table.

ASSUMPTION list for 3e:
- Operand order: `54 dst src`, from memory.
- Cost: 7 cycles per byte (opcode fetch, two operand fetches, one read, one write, two internal cycles).
- DBR is updated only when C reaches $FFFF.
- Interrupts can be taken between bytes, because the opcode re-executes.
- MVN and MVP leave P unchanged.

## Debug: PPU register view and queue-level audio pacing

- `Ppu::register(addr)` returns the last value written to a write-only register ($2100–$2133). `Ppu::scroll_values()` returns the eight scroll values. Both read state only. Exposed as `Machine.ppu_registers()`.
- Tests: `register_view_reports_write_only_registers_only`, `scroll_view_reports_combined_values`, `tests/test_ppu_registers.py`.
- With audio on, the app runs a frame only while the device queue holds less than 60 ms of sound (7680 bytes). With audio off, frames are paced on the wall clock.
- Tests: `tests/test_pacing.py` (five tests). Not yet checked in a play session.
- Register reading at frame 400 (Super Mario World title screen): TM $15, TS $02, BGMODE $09, CGWSEL $12, CGADSUB $20, COLDATA $33. Bit meanings used for this reading are from memory.
- Counts: 444 Rust, 116 pytest.

ASSUMPTION:
- AUDIO_TARGET_MS = 60 is chosen by hand; tune after play tests.
- AUDIO_WAIT_SECONDS = 0.002 is a polling interval chosen by hand.
- CGWSEL, CGADSUB and COLDATA bit meanings (see above).

## 7c follow-up: TM gating, window register view, play test

- Mode 1 draws BG1, BG2 and BG3 on the main screen only when their TM bits (0-2) are set. TS is not drawn; subscreen composition belongs to colour math.
- Spec correction: `test_bg1_tile_from_vram_reaches_the_framebuffer` now writes TM=$01 before expecting BG1 pixels. The supplied register reference says TM bit 0 enables BG1 on the main screen (0 = disabled), so the test had relied on BG1 drawing with TM=0. The expected pixel is unchanged.
- Rust mode-1 tests set TM=$07 in their setup. `tm_selects_which_background_layers_are_drawn` covers BG1, BG2 and the backdrop.
- `ppu_registers()` also reports WOBJSEL, WH0-WH3, WBGLOG and WOBJLOG for the colour-math diagnosis.
- Play test (one session, user report): with the 60 ms queue-level pacing, the audio glitches are gone.
- Known gap: colour math (CGWSEL, CGADSUB, COLDATA) is not implemented. The sky is black because of that. The clouds and rocks are probably BG2 pixels on the subscreen, which the renderer no longer draws on the main screen.

ASSUMPTION:
- AUDIO_TARGET_MS = 60 is still hand-picked; keep it until a longer session confirms it.

## 7f: colour math (fixed colour, add/subtract, half, math window)

- COLDATA accumulates into `Ppu::fixed_colour` (BGR555). Each write changes only the channels it selects. The field is saved in the PPU chunk, so STATE_VERSION moves 17 -> 18. Older save states are refused.
- `colour.rs`: window areas (WOBJSEL bits 5-4 and 7-6, WH0-WH3), mask logic (WOBJLOG bits 3-2), CGWSEL gates for math and force-black, CGADSUB enable bits, add/subtract with saturation, half.
- `render.rs`: samples the three layers; takes the front-most opaque main pixel (TM) and subscreen pixel (TS, only when CGWSEL bit 1 is set); applies math; then brightness. The fixed colour stands in for an empty subscreen.
- Scope: math window only. BG/OBJ window masks, TMW and TSW are not modelled. Modes other than 1 draw the backdrop unblended.
- Prediction from the frame-400 register values: math at x < 62 and x > 194, with the backdrop tinted red 19 there. Not yet confirmed in a play session.
- Tests: `colour.rs` (9), `render.rs` (3 new), `tests/test_colour_math.py` (1).

ASSUMPTION:
- A window area value of 3 is treated as outside. The reference lists 2 as outside and does not list 3.
- Subscreen priority: the front-most opaque pixel, with no priority comparison. This is the proposal you agreed to; the reference marks the rule "XXX".
- Colour math is applied after layer composition and before brightness.
- Half is ignored on a transparent subscreen when CGWSEL bit 1 is set. When bit 1 is clear, the fixed colour counts as a pixel and may be halved (reference half-colour note).
- Force-black uses the CGWSEL bits 7-6 encoding from the reference (3 always, 2 math window, 1 outside, 0 never).
- Math reads COLDATA as it stands when the line is drawn at its scanline start.
- CGWSEL, CGADSUB and COLDATA bit meanings are now taken from the supplied reference. The second source is still open.
## 7f play test: findings (frames 400 and 600)
- A/B at frame 400: CGWSEL $02 (math always) gives a clear sky with no box. CGWSEL $12 gives the box. The box comes from the math window, not from the sky layer.
- Window values on lines 118-119, 128-129 and 165-166 are WH0=$00, WH1=$FF, a full-width window on those rows. The stripes probably come from these rows. Source of the writes not yet checked (HDMA or CPU).
- OPEN: CGWSEL bits 5-4. The supplied reference reads 1 as "math inside the math window". Another documentation reading calls these bits "prevent colour math", which reverses the regions. The test `test_fixed_colour_shows_only_inside_the_window` encodes the supplied reading and may need reversing. Needs a second source.

## 7f follow-up: window selector, tall maps, CGWSEL region check
- Code in 2f58b13, README in 2080442.
- Spec correction: window selector bits are enable (bit 1) and invert (bit 0). 0 and 1 disable, 2 inside, 3 outside. The 7f notes had 1 as inside and 2 as outside, so the math window was inverted. Tests: `math_window_area_follows_the_selector_bits`, `two_windows_combine_with_wobjlog` ($A0), `fixed_colour_adds_to_the_backdrop_only_inside_the_math_window`, and `tests/test_colour_math.py`.
- Fix: a 32x64 BG map places its lower screen at +$800 for each screen column. Test: `tall_map_puts_the_second_row_at_0x800`.
- CGWSEL bits 5-4 (prevent colour math) and bits 7-6 (clip to black) are confirmed as regions by a second source: math is prevented outside the math window for bits 5-4 = 1, so math applies inside, and clipping applies outside for bits 7-6 = 1. The second source names the regions but gives no numbers.
- Also confirmed by the second source: colour math is not halved when the colour is clipped; the fixed colour is the subscreen backdrop; WOBJLOG bits 3-2 are the colour window's logic; WOBJSEL bits 7-4 are the colour window areas; CGADSUB bit 7 is subtract and bit 6 is half.
- Play test, frame 400: CGWSEL $02 (math always) gives a clear sky with no box. CGWSEL $12 gives the box. The sky is BG2 on the subscreen, added to the backdrop.
- Window values WH0=$00 WH1=$FF on lines 118-119, 128-129 and 165-166 at frames 400 and 600. Other lines keep WH0=$3E WH1=$C2.
- Trace tool error: /tmp/dma_trace.py read $420B and $420C through peek(). Both are write-only, so the reads return open bus. The MDMAEN and HDMAEN columns, the "still set" lines, the "first HDMA" enable decisions and the per-channel line ranges from that run are invalid. Do not use them.
- Core state: `dma.hdmaen` holds the last $420C write, and `dma.hdma_running` is set from `hdmaen` at frame start (hdma.rs line 32). The trace needs a read-only accessor for these.
- Hypothesis, unconfirmed: ch7 (ctl $41, indirect, dest $2126, mode 1) matches the window writes. Enablement is not yet shown.
- OPEN: why the window stays at x 62-194 on most lines.
ASSUMPTION:
- Numeric encodings of CGWSEL bits 5-4 and 7-6 (0 never, 1 outside, 2 inside, 3 always for clipping; the same for prevention, as the earlier reference gave for math). The second source gives regions only.
- Window logic and screen order: as in the earlier 7f and follow-up notes.

## 7f follow-up 2: HDMA accessors and channel 7 trace
- Added read-only `hdma_enable()` and `hdma_running()` on `Machine` (bindings-python/src/lib.rs). They change no state, so STATE_VERSION stays 18. Test: tests/test_hdma_accessors.py.
- The earlier trace used peek() on $420B and $420C. Those registers are write-only, so the reads were invalid. This trace uses the accessors and replaces the earlier enable data.
- Frame 400: ch7 enabled from line 0 (ctl $41, indirect, mode 1, dest $2126/$2127). Table at $00927C, indirect bank $00. Table bytes F0 A0 04 F0 80 05: two repeat entries of 112 lines, data at $00:04A0 and $00:0580. Together they cover lines 0-223.
- $420C mask: $80 at line 0, $00 at line 226, $80 at line 242. Samples are mid-line, in V-blank.
- Confirmed: ch7 is the source of the per-line WH0/WH1 writes. The data is in WRAM $0004A0-$0006 5F, written by game code that is not yet identified.
- OPEN: hdma_running stays $80 through line 261, though the visible entries end at line 223. Either the table continues past line 223 or the running bit is not cleared at the end of the table. The table walk will settle this.
- OPEN: why most lines show WH0=$3E/WH1=$C2 and a few lines show $00/$FF.
ASSUMPTION:
- The table walk reads the channel registers as they stand at line 0 mid-line. If the core advances the table pointer during transfers, the decode will not match the core's values.
- Indirect data addresses wrap at 16 bits within the bank. Not tested.

## Multiply and divide unit

- Where: `core/src/sysregs.rs`. `$4202` multiplicand; `$4203` multiplier (the write starts the multiply); `$4204/$4205` dividend; `$4206` divisor (the write starts the divide). Results: quotient in `$4214/$4215`; product or remainder in `$4216/$4217`.
- Model: results are computed at the write that starts the operation. Early reads inside the hardware wait are not modelled.
- Divide by zero: quotient `$FFFF`, remainder equal to the dividend.
- Why it matters: the routine at `$00:CC14` reads the quotient from `$4214` and multiplies at `$4202/$4203`. Without the unit those reads returned open bus.
- SREG chunk grows by 7 bytes (`mul_a`, `dividend`, `quotient`, `product_or_remainder`). `STATE_VERSION` 18 to 19.
- Tests: eight in `sysregs.rs`; `tests/test_mul_div.py` (two).

ASSUMPTION:
- Results are computed at the write. The 8-cycle multiply and 16-cycle divide waits are not modelled, so early reads inside the wait are unverified.
- Divide by zero gives quotient `$FFFF` and remainder equal to the dividend.

## Reference findings (snes9x source, relayed by the user; not hardware evidence)

- HDMA: the entry for line N+1 is read during line N's H-blank. Matches our prefetch at dot 274.
- Zero count: the channel is cleared in the same event. Our core skips the H-blank after line 223, so this does not match yet.
- `$2126/$2127` written mid-line: the current line renders with the old values; the new value applies from the next rendered line. Exact `FLUSH_REDRAW` condition not checked.
- Divider: results are immediate on the `$4206` write in the reference, which matches our model.

ASSUMPTION: these are behaviour observations from one emulator's source. Timing against hardware is unverified.

## HDMA terminator at line 223
- Change: `frame.rs` runs the H-blank HDMA step on line 223 too (`usize::from(line) < FB_HEIGHT`). That step reads the entry for line 224, so the zero terminator clears the channel, as in the reference.
- Test: `hdma_terminator_is_read_at_the_h_blank_of_line_223`. It waits for the frame boundary before timing, because line 0 starts there.
- Fact from `start_video` and the probe: `start_video` schedules the first scanline event at the next line boundary. `hdma_init` runs only at line 0, the frame boundary, so the channel table is first read there. The test waits for that boundary before timing.
- Test errors found while fixing (both in the test, not the emulator): (1) the first versions timed from the moment `start_video` was called, so every check ran before line 0. A probe showed `hdma_running` at 0 on every line, with `table_addr` at 0. (2) The first draft used repeat entries (`$F0`). A repeat entry reads a data byte per line, so a 112-line block needs 112 bytes. The test now uses hold entries (`$70`, bit 7 clear).
- ASSUMPTION: if a table held data for line 224, that transfer would run in V-blank. Not tested.
- Tool note: `window_code.py` prints master clocks within the line (0 to 1363), not dots. Divide by 4 for dots. Calls to the window routine are about 1,790 master clocks apart.

## Milestone 7e part 1: OAM decoding and sprite line coverage

What this step does: decodes the 128 OAM entries (low table, 4 bytes each; high table, 2 bits each) and works out which screen lines each sprite covers. It draws nothing yet, so the framebuffer does not change.

Facts used, with their status:
- ASSUMPTION: OBSEL size table (bits 7-5), from memory. Pairs are in `sprites.rs`.
- ASSUMPTION: the sprite top line is Y, with no offset, and Y wraps at 256. This replaces the Y + 1 written earlier in this step. That offset came from NES habit, not from a source. Evidence: a 32-line sprite at Y 224 is fully hidden only with no offset (indirect, from a SNESdev wiki excerpt). Verify in a play-test against a sprite of known position.
- ASSUMPTION: X is a 9-bit signed value (-256 to 255), from the low byte plus bit 8 in the high table.
- ASSUMPTION: low-table attributes: bit 7 V-flip, bit 6 H-flip, bits 5-4 priority, bits 3-1 palette, bit 0 tile bit 8.
- ASSUMPTION: high table at $200 + index / 4, shift (index % 4) * 2; bit 0 of the pair is X bit 8, bit 1 is the size flag.

Not decided yet (part 2):
- Resolved (ASSUMPTION, two references agree): name base is bits 2-0 times 16 KB. Bit 2 adds 64 KB, which wraps in 64 KB VRAM, so the snes9x checklist's (bits 1-0) << 14 gives the same address. Tiles 000h-0FFh are at base + tile * 32. Tiles 100h-1FFh are at base + 0x2000 + (nn << 13) + (tile - 0x100) * 32, where nn is bits 4-3 and 0 means no gap. The snes9x 'N << 13' and the memory '(N + 1) << 13' describe the same address once the first 8 KB page is counted. Coded in part 2.
- Per-line limits (32 sprites, 34 8x8 tiles) and OAM priority rotation ($2103 bit 7).
- Sprite priority against the BG layers (the mode 1 order in `render.rs` has no OBJ entries yet).

Tests: nine in `core/src/ppu/sprites.rs`, all ROM-free.

## Milestone 7e part 1: corrections from the spec excerpts

- Y offset: corrected to no offset (see the top-line entry above). The Y + 1 was my error.
- Per-line overflow flags: the excerpt cites $4215. The flags are STAT77 at $213E: bit 7 is time over (more than 34 eight-pixel slices on a line), bit 6 is range over (more than 32 sprites on a line). $4215 is the divider's quotient high byte in the register sheet.
- OBSEL size table: matches Anomie's regs.txt and FullSNES. Both are quoted excerpts, not the datasheet.
- OAM attributes and the high table: match the FullSNES excerpt. Single source.
- Mode 1 BG order in `render.rs` (ORDER_NORMAL and ORDER_BG3_TOP) matches the regs.txt chart. Sprite entries are added in part 2.
- OAM priority rotation ($2103 bit 7) is not implemented. The current code reads only bit 0 of $2103.
- Overlap rule (ASSUMPTION, from the excerpt): the lowest-index opaque sprite pixel is the OBJ pixel, and its priority attribute is the one compared with the BG layers.
- OBJ palettes 4-7 may take colour math (from the FullSNES excerpt). Part 2 needs a source ID for these pixels.
- OBJ palette base in CGRAM (128 + palette * 16) is ASSUMPTION; the excerpts do not state it.
- Name base and gap formulas: see the resolved entry above.
## Milestone 7e part 2a: sprite line limits and tile addressing
- ASSUMPTION: the per-line candidates are the first 32 in-range sprites in OAM order. Sprites off the left or right edge still count toward the range limit.
- ASSUMPTION: the time limit is 34 eight-pixel slices (width / 8 per sprite). The first sprite that does not fit sets the time flag, and every later sprite on that line is dropped.
- The range flag still reports a 33rd in-range sprite after the time flag is set. STAT77 bit 6 is range over; bit 7 is time over (spec excerpt).
- Flags are computed per line and stored in part 2b. The $213E read is not wired in that step, because bits 5-0 of STAT77 (open bus and version) are not in the excerpts.
- ASSUMPTION: 16x16 and larger sprites step through 8x8 parts across the 16-tile row. The step wraps inside that row and keeps bit 8.
- ASSUMPTION: flips apply over the whole sprite before the split into parts.
- ASSUMPTION: the name base is bits 2-0 in 16 KB steps, and the address wraps at 64 KB of VRAM.
- ASSUMPTION: the name gap is linear, nn << 13 from bits 4-3, added after tile 0FFh. The excerpt gives "8K-byte steps". The value for nn = 3 is not checked by play-test.
- Tests added: 9 (sprites.rs).
## Milestone 7e part 2a: correction to the overflow flag timing
- Correction: STAT77 bits 6 and 7 are not per line. They are set during the frame and stay set until the end of V-blank (regs.txt wording, from the excerpt). The earlier plan to reset them at line 0 is replaced: part 2b keeps them as frame state and clears them when V-blank ends.
- ASSUMPTION: the flags are set whether or not OBJs are enabled and whether or not the screen is forced blank, as the excerpt says.
- Open: wiring $213E reads. The existing test expects $213E to read as open bus. Changing that test needs a spec-backed reason, and bits 5-0 (open bus and version) must be settled first. Not in part 2b.
## Milestone 7e part 2b: sprite drawing in mode 1
- Scope: sprites are drawn in BG mode 1 only. Other modes still fill the backdrop. The overflow flags are not wired in this step (see 2b-ii).
- ASSUMPTION: sprite CGRAM index = 128 + palette * 16 + colour index.
- ASSUMPTION: mode 1 sprite priority order is the regs.txt chart, decoded. Normal: OBJ3, BG1 hi, BG2 hi, OBJ2, BG1 lo, BG2 lo, OBJ1, BG3 hi, OBJ0, BG3 lo. With BGMODE bit 3: BG3 hi, OBJ3, BG1 hi, BG2 hi, OBJ2, BG1 lo, BG2 lo, OBJ1, OBJ0, BG3 lo. One source.
- ASSUMPTION: the lowest OAM index with an opaque pixel in a column wins that column.
- ASSUMPTION: sprite colour math applies only to palettes 4-7, with CGADSUB bit 4. Single source (the regs.txt note).
- ASSUMPTION: sprite row = (line - Y) mod 256. The line limit keeps only sprites whose row is inside their height.
- Palette index 0 is transparent for sprites.
- Tests added: 8 (the sprite tests in render.rs).

## Milestone 7e part 2b-ii: overflow flags as frame state

- STAT77 bit 6 (range over: more than 32 sprites on a line) and bit 7 (time over: more than 34 eight-pixel slices on a line) are frame state. They are two bools in `Ppu` (`range_over`, `time_over`), saved in the PPU chunk. `STATE_VERSION` goes from 19 to 20.
- `render_line` sets them from `sprites::sprites_on_line` for every visible line, before the forced-blank and non-mode-1 returns. regs.txt says the flags are set whether or not OBJs are enabled.
- ASSUMPTION: the flags are also set on forced-blank lines (regs.txt wording, not confirmed on hardware).
- `set_in_vblank(false)`, called from `frame.rs` at line 0, clears both flags. They hold through V-blank.
- The `$213E` read is not wired in this step. Bits 5-0 (open bus and version) are unresolved; see the 2a correction block.
- Not modelled yet: OAM priority rotation (`$2103` bit 7). Only bit 0 of `$2103` is read.
- ASSUMPTION carried from 2a: `MAX_PER_LINE = 32` and `MAX_SLICES = 34`.
- Tests added: 4 (range and time flags, forced-blank flags, save/parse round trip).
- Deviation from the plan (2b-i notes, appended here): the sprite colour-math helper is `math_enabled_for_source` in `render.rs`. `colour.rs` is unchanged in this step.
- Play-test (user, Super Mario World, working tree with 2b-i and 2b-ii): Mario, coins and the Nintendo logo draw. The sprite Y top-line ASSUMPTION is not yet checked against a measured comparison (plan step 8).

## Milestone 4c: HiROM and header selection

Cartridges are mapped by header selection. `header::select` scores a LoROM candidate at `$7FC0` and a HiROM candidate at `$FFC0`. The higher score wins, ties go to LoROM, and a minimum score of 3 is required. The selected `MapKind` routes `map::decode` and `map::access_cycles` to `lorom` or `hirom`.

Changes:
- `core/src/bus/map.rs` (new): `MapKind { LoRom, HiRom }` and the dispatch functions.
- `core/src/bus/hirom.rs` (new): HiROM decoder and bus timing.
- `core/src/bus/header.rs`: `parse_block(block, kind)`, `score`, `select`, `candidate`. `parse_lorom` removed.
- `core/src/bus/lorom.rs`: timing body moved into `timing(bank, offset, fast_rom, sram_window)`. Behaviour unchanged.
- `core/src/bus/mod.rs`: `map` and `header` fields, `cart_header()`, `map_kind()`. All decode and timing calls go through `map::`.
- `bindings-python/src/lib.rs`: `rom_info()` reports the selected header, with new keys `map` and `checksum_ok`.
- `tests/test_header.py`: rewritten. Three tests: LoROM fields, bad checksum flagged, HiROM selected at `$FFC0`.

Spec corrections (behaviour changes, stated):
- `parse_block` no longer returns None on a bad checksum or a HiROM-style map byte. The old Rust tests `rejects_a_bad_checksum_pair` and `rejects_hirom_style_map_mode` are replaced by `bad_checksum_is_flagged_not_rejected` and `hirom_style_map_mode_parses_as_hirom`. The checksum is one score input, not a gate. Reference: snes9x scores the checksum as a soft value in `ScoreLoROM` and `ScoreHiROM` (memmap.cpp), not as a rejection.
- `rom_info()` returns the selected header with `checksum_ok` False, where it previously returned None.
- Python `test_bad_checksum_gives_no_header` is replaced by `test_bad_checksum_is_flagged_not_rejected`.
- `parse_lorom` is removed; `header::select` replaces it.

ASSUMPTIONs:
- HiROM layout: banks `$40–$7D` and `$C0–$FF` are full-bank ROM. Banks `$00–$3F` and `$80–$BF` map offsets `$8000–$FFFF` to ROM at `bank & $3F`. Checked only against the synthetic tests and one HiROM cartridge's header.
- HiROM SRAM window: banks `$20–$3F` and `$A0–$BF`, offsets `$6000–$7FFF`, 8 KB per bank, linear index `(bank & 0x1F) * 0x2000 + (offset − 0x6000)`.
- HiROM banks `$F0–$FD` lower half are ROM with ROM timing. Under LoROM they are SRAM at 8 cycles. Unverified.
- Header scoring weights: checksum OK +2; map bit 0 agrees with the candidate kind +1; reset vector at or above `$8000` +1; title all printable `0x20–0x7E` +1. `MIN_SCORE` = 3. Ties go to LoROM.
- No state version change. The map kind follows from the header of the loaded ROM, which the save-state ROM CRC already pins. `STATE_VERSION` stays 20.

Tests:
- `cargo test -p sdnes-core`: 513 passed (498 before).
- `python -m pytest -q`: 121 passed (120 before; `test_header.py` now has 3 tests).

Open:
- `core/src/cpu/access.rs` line 74 still calls `lorom::access_cycles`. It differs from the HiROM timing only for banks `$F0–$FD` (lower half). Switch to `bus.map_kind()` once the file is pasted.
- Super Bomberman 2 (USA) trace not yet re-run after this milestone.
- README Known gaps: add HiROM status after the trace.

## Debug: SPC700 register accessor

`Apu::spc_registers()` and `Machine.apu_spc_regs()` return the SPC700 registers as of the last catch-up. They are read-only and debug-only: they change no emulation state. Used by `scripts/spc_ipl_reentry.py`.

ASSUMPTION: none.

## IPL protocol rewrite (follow-up to A3)

### What changed
- `core/src/apu/ipl.rs` is rewritten. The routine is 62 bytes at `$FFC0-$FFFD`, plus the reset vector `C0 FF`. CLRP is kept at `$FFC0`.
- The old routine indexed from flag - 1 and fell back into block setup in the middle of a block. That was the root of the handshake fault.
- The new routine reads each header once. It treats the flag as a boolean: 0 is an entry, nonzero is data. Each data block starts its counter at 0 and waits for port 0 to hold 0 before the first byte.
- Within a block, the routine never returns to header reading.

### Withdrawn claims
- The `$01` flag rule (an ASSUMPTION that a block flag must be `$01`) is withdrawn. Any nonzero flag is data.
- The `(last index + 2) | 1` block-end kick is withdrawn as an exact value. The block ends on a window instead (below).
- The PSW claim that entry is `$02` only when V and H were clear is withdrawn. The tests check Z, N and P, and the registers, not the whole PSW.

### Protocol rules
1. Announce: the IPL writes `$AA` to port 0 and `$BB` to port 1, then waits for exactly `$CC` on port 0. Other values are ignored. This happens once.
2. Header: the CPU writes the destination low byte to port 2, the high byte to port 3, the flag to port 1, then the kick to port 0. The IPL reads them and echoes the kick on port 0.
3. Entry (flag 0): the IPL jumps to the destination with A = X = Y = 0 and SP = `$EF`. N = 0 and Z = 1 come from the `MOV X,A` that tests the flag.
4. Data (flag nonzero): the counter Y starts at 0. The IPL waits until port 0 holds 0.
5. Each byte, in reference order: when port 0 equals Y, read port 1, echo Y on port 0, store the byte at destination + Y, then increment Y. Y wraps at 256 and the page in `$01` advances.
6. Block end: `CMP Y,$F4` gives N = 1 when port 0 is 1 to 128 ahead of Y, modulo 256. The IPL then reads the next header.
7. Port 0 behind Y (1 to 127 behind) gives N = 0, and the IPL keeps waiting. This is not an error.

### Echo-before-store order
The echo of index k is visible on port 0 before the store to `dest + k` has run. The CPU side must let the SPC run after its last echo before it reads RAM. The Rust test helper `upload_block` does this with `run_for(10)`. The Python helper `upload_block` does it with `settle(m)`. Without this, the last byte of a block reads back as zero. This is a test-side requirement. The routine itself is correct.

### Test changes (spec corrections)
- `upload_block` takes a flag argument. `send_entry` is replaced by `send_header`, which waits for the echo of the kick.
- The old `DEC Y` and `(last + 2) | 1` tests are replaced.
- New tests: `only_cc_starts_a_header`; `a_flag_other_than_one_is_data_and_stores_from_counter_zero`; `a_counter_behind_y_keeps_waiting_and_stores_nothing`; `a_kick_128_ahead_of_y_ends_the_block`; `a_kick_129_ahead_of_y_keeps_waiting`.
- Kept: `reset_vector_points_at_the_routine`, `zero_fill_clears_low_ram_but_not_address_zero`, `the_index_wraps_and_the_page_advances`.
- The Rust count goes from 513 to 518, which is the five new tests. The Python count stays at 121.
- Backing for these changes is the relayed snes9x IPL behaviour: the block-setup reads, the byte loop's read-echo-store order, and the two `bpl` exit checks on `Y - port 0`.

### PSW reset (spec correction, pending)
The relayed snes9x reset table gives PSW `$02` (Z set). This core resets PSW to `$00`. The IPL no longer depends on the reset PSW. The core change is not in this commit and will go in a separate commit with its own notes entry.

### ASSUMPTIONs
- `8F` takes its immediate byte first, then its direct-page byte. The relayed `8f aa f4` supports this, and `spc700.rs` decodes it that way.
- The block end is decided by one read of port 0 at `$FFE9`. The reference re-reads port 0 at `$FFEB` before deciding. The two differ only if port 0 changes between the reads. Not tested.
- The behind-by-128 case has N = 1, so it reads as a block end, the same as ahead by 128. The reference's exact rule for this case is not verified. The window is treated as 1 to 128 ahead.
- Entry carry is whatever the last compare left. CLRP clears P at the start.
- The routine needs at least one byte in each data block. A zero-length block would wait forever for counter 0.

### Not verified
- The hardware handshake. The unit tests cover the protocol, not Super Bomberman 2. Hardware status is checked next with `apu_handshake_log`.
- `audio_dropped` and the sprite Y question remain open.

Verification: `cargo test -p sdnes-core` 518 passed; `python -m pytest -q` 121 passed.

## BG line offset: output row + 1 (Super Bomberman 2 intro sliver)

Found while diagnosing the Super Bomberman 2 intro. A one-pixel sliver of an
aircraft sprite showed above the top letterbox bar at output row 0.

- Cause: with VOFS 1023 (-1), the renderer read map row 1023 on output row 0.
  That tile row is empty, so the sprite behind it showed. snes9x stores
  VOffset + 1 for every BG line (gfx.cpp L271-296), so its output row 0 reads
  map row 0, an opaque black tile.
- Correction: BG vertical lookup uses output row + 1 + VOFS, as
  `BG_LINE_OFFSET` in `core/src/ppu/render.rs`. Applies to BG1-BG4 vertical
  scroll. Sources: snes9x gfx.cpp L271-296; tileimpl.h L699-702 (mode 7 also
  uses Line + 1).
- Geometry check (Super Bomberman 2, frame 480): before the fix, letterbox rows
  1-48 and 193-223, picture rows 49-192. After the fix, rows 0-47 black,
  48-191 picture, 192-223 black, which is the 48/144/32 split of the map.
- OBJ is unchanged. Sprite rows start at the raw OAM Y (user correction).
- ASSUMPTION: the +1 is taken from the snes9x relay. The Super Bomberman 2
  geometry supports it, but it has not been tested on hardware.
- Open, not in this change: snes9x renders output row C as hardware scanline
  C + 1 (FIRST_VISIBLE_LINE = 1). Our frame.rs renders row C at scanline C, so
  per-line HDMA entries appear one row lower in our output than in snes9x. This
  affects per-line effects, including the title-screen window table. Needs its
  own change and tests.
- Test update: `tile_flips_mirror_horizontal_and_vertical` now sets BG1VOFS to
  1023 (-1 in 10 bits) before its vertical-flip check. Under BG_LINE_OFFSET,
  output row r reads BG line r + 1, so the -1 keeps the test's original row
  meaning. This is a spec correction backed by the same snes9x relay. No
  assertion was relaxed.
- Play test (not hardware): the Super Bomberman 2 intro sprite sliver and the
  main-menu pink stripe are gone after this change.

## Milestone 7g-i: mode 7 registers and live multiply

Stored in core/src/ppu/mode7.rs:
- $211B-$2120 (A, B, C, D, centre X, centre Y): each write takes the shared
  latch as its low byte and the written byte as its high byte, then becomes
  the latch (snes9x ppu.cpp L574-577, relayed).
- $210D and $210E also set the mode 7 offsets from the same latch, and become
  the latch (ppu.cpp L462-474, relayed).
- $2134-$2136: signed 16 x 8 product of A and the high byte of B, computed from
  the current registers on every read. An earlier note called this stale; that
  was wrong, because snes9x recomputes whenever A or B changed since the last read.

Not in this step: M7SEL decode, 13-bit sign extension of centre and offsets,
rendering (7g-ii, 7g-iii).

Save chunk: the PPU chunk carries the mode 7 block (latch byte, then eight
16-bit values: A, B, C, D, centre X, centre Y, H offset, V offset). STATE_VERSION 20 -> 21.

Closed by relay:
- Mode 7 VRAM layout ASSUMPTION: VRAM1 = Memory.VRAM + 1 (tileimpl.h L541, L650).
  Map bytes at even addresses, pixel bytes at odd addresses.
- BG1 mode 7 depth is D+7, fixed (tileimpl.h L513-522; gfx.cpp L413-418).
  The value of D is not yet relayed (needed for 7g-iii).

Corrections, not yet changed in code:
- The per-register BG scroll flip-flop (ASSUMPTION in ppu/mod.rs write_scroll)
  conflicts with the relayed shared BGnxOFSbyte for $210D and $210E. Fix after
  the $210F-$2114 handlers are relayed.
- BG1HOFS low three bits: snes9x takes them from the old HOffset bits 8-10
  (ppu.cpp L462-467), not from the latch. Same follow-up.

ASSUMPTION list for this step:
- The shared latch covers $210D, $210E and $211B-$2120 only. BG2-BG4 scroll
  writes are treated as not touching it, until ppu.cpp $210F-$2114 is relayed.
- The product uses the high byte of matrix B as a signed multiplier (snes9x
  MatrixB >> 8).

## Milestone 7g-ii and 7g-iii: mode 7 fetch and composition
Combined in one commit: the fetch has no caller on its own, and the chain runs
clippy with -D warnings.

Fetch (core/src/ppu/mode7.rs, Mode7::row):
- Source X and Y per column from A-D, centre and offsets (tileimpl.h L537-603).
  CLIP_10_BIT_SIGNED is tileimpl.h L509. The 13-bit sign extension of centre
  and offsets is (v << 19) >> 19 (L563-567).
- Source row = output row + 1, the BG line offset (tileimpl.h L699-702).
  With M7SEL bit 1 set, the source row is 255 - (output row + 1).
- M7SEL (ppu.cpp L561-570): repeat = bits 7-6, with value 1 treated as 0;
  bit 1 V-flip; bit 0 H-flip.
- Wrap (repeat 0): positions masked to 10 bits. Repeat 2: outside the map is
  transparent. Repeat 3: outside the map uses tile 0.
- Map: the byte at ((Y & ~7) << 5) + ((X >> 2) & ~1) gives the tile.
  Pixel bytes are at 1 + tile * 128 + ((Y & 7) << 4) + ((X & 7) << 1)
  (VRAM1 = VRAM + 1, tileimpl.h L541). This closes the layout ASSUMPTION
  from 7g-i.
- Index 0 is transparent.

Composition (render.rs):
- Sprite depth is D + 4 + 4p for OAM priority p (gfx.cpp L785; DrawOBJS(D + 4)
  at L340). The relay confirms ORDER_NORMAL and ORDER_BG3_TOP against DO_BG
  (gfx.cpp L346-411).
- Mode 7 order with D = 32: OBJ 3 (48), OBJ 2 (44), OBJ 1 (40), plane (39),
  OBJ 0 (36). ORDER_MODE7 uses Step::Bg(0, false) for the plane.
- Layers 1 and 2 are removed in mode 7.
- The plane's colour index is the CGRAM index directly (8 bpp, no palette
  bits). Colour math on the plane uses CGADSUB bit 0.
- D for the sub-screen is 32 if $2130 bit 1 is set, else 0 (gfx.cpp L308-330).
  Only relative order matters here, so the code uses D only through the table.

Not in this step: BG2 EXTBG ($2133 bit 6; depths D+3 and D+11), mosaic,
and window masks on the plane.

ASSUMPTIONs:
- Mode 7 values are read when the line is drawn, not captured per output row
  as snes9x does (gfx.cpp L271-296). They differ only if a register changes
  between the line event and the draw.
- The renderer reads M7SEL from the register file, so the PPU keeps every
  write to $2100-$2133 there. Check with `grep -n "regs" core/src/ppu/mod.rs`.

Open: DrawOBJS sets GFX.Z1 = 2. The sprite pixel writer's depth compare is not
yet relayed. The ordering uses only Z2.

## Scroll latch: one shared BGnxOFS latch

snes9x (`ppu.cpp` L462–504, relayed): all eight BG scroll registers, `$210D`–`$2114`, share one latch (`BGnxOFSbyte`).

- Horizontal (`$210D`, `$210F`, `$2111`, `$2113`): offset = (new byte << 8) | (latch & ~7) | ((old offset >> 8) & 7).
- Vertical (`$210E`, `$2110`, `$2112`, `$2114`): offset = (new byte << 8) | latch.
- Then latch = new byte.

`$210D` and `$210E` also set the mode 7 offsets from the separate mode 7 latch (`M7byte`). That latch is unchanged.

Our code: `write_scroll` in `core/src/ppu/mod.rs` implements the rules above. Storage keeps the full 16-bit value, because the next horizontal write reads bits 8–10. `scroll_values()` masks to 10 bits (`SCROLL_MASK = 0x03FF`) for the renderer and the Python `scroll` key.

ASSUMPTION: the renderer uses only the low 10 bits. `Layer::sample` moduli are at most 1024 (1 or 2 maps × 32 tiles × 8 or 16 pixels), so bits 10 and above cannot change a sampled position.

ASSUMPTION: mode 7 per-line values are read at draw time, not captured per line as snes9x does (`gfx.cpp` L271–296). They differ only if a mode 7 register changes between the line event and the draw.

Save format: eight `u16` offsets, then one `u8` latch, replacing eight optional low bytes. `STATE_VERSION` 21 → 22.

Test changes (stated):
- `render_state_round_trips` (`render.rs`): comment changed; `scroll_low[0] == Some(0x34)` replaced by `scroll_latch == 0x03`, the last byte written.
- New module `scroll_latch_tests` in `mod.rs` (3 tests): shared latch across registers; horizontal write keeps old bits 8–10 in its low three bits; `scroll_values()` reports only ten bits.
- Unchanged and passing: `scroll_view_reports_combined_values`, `scroll_registers_combine_low_then_high_bytes`, `wide_map_puts_the_second_column_at_0x800`, `tall_map_puts_the_second_row_at_0x800`, `tile_flips_mirror_horizontal_and_vertical`.

Counts at this commit: 540 Rust, 125 pytest.

## Output row mapping and the BG line offset

- snes9x renders output row C during hardware scanline C+1 (`ppu.h` L10, `FIRST_VISIBLE_LINE 1`; `cpuexec.cpp` L407–408, `RenderLine(V_Counter - FIRST_VISIBLE_LINE)`). Scanline 0 is never rendered.
- This core renders output row C during scanline C. `BG_LINE_OFFSET = 1` in `render.rs` makes BG layers read map line C+1, matching snes9x's labelling (commit `817a868`).
- Sprites are not offset: the top line is Y (settled).
- snes9x marks its HDMA and render-start constants `FIXME: not true` (`snes9x.h` L91–95). The per-line timing gap in the README is labelling only. An earlier claim that HDMA lands one row low was wrong.
- ASSUMPTION: the BG offset is the only row-labelling difference that affects output. Verified only on Super Bomberman 2 and Super Mario World.

## PSW reset: snes9x value $02

- snes9x `SMP::reset()` (`smp.cpp` L35-66) sets `p = 0x02`, which is Z set. Our reset zeroed every register, so PSW was `$00` after reset. `Spc700::reset` now sets PSW to `$02` after zeroing the rest.
- ASSUMPTION: the power-on values come from snes9x's reset, not from hardware. The chip's power-on PSW is not verified.
- The IPL does not depend on the reset PSW. Its first conditional branch (`BNE` in the zero loop) follows `DEC X`, which sets the flags it reads.
- Test added: `psw_reset_tests::reset_sets_psw_to_the_snes9x_value`.

## Sprite selection: snes9x normal path

Source: snes9x `SetupOBJ` normal path (`gfx.cpp` L571, L578-584, L602-615, L620), `DrawOBJS` (L762-771), and `Settings.MaxSpriteTilesPerLine` default 34 (`snes9x.cpp` L304).

- A sprite is listed on a line only if it overlaps the screen horizontally: `HPos > -W && HPos <= 256`, with X -256 read as 0. Off-screen sprites do not count toward the 32-sprite range limit or the slice budget.
- Slices for a listed sprite are clipped: `(W + HPos + 7) >> 3` when HPos < 0, `(256 - HPos + 7) >> 3` when HPos + W > 255, otherwise `W >> 3`.
- The time flag (STAT77 bit 7) is set when the listed sprites use more than 34 slices. Listed sprites are kept in OAM order, up to 32. A 33rd on-screen sprite sets the range flag (bit 6).
- Drawing: a listed sprite is drawn only when the slices of the listed sprites after it sum to less than 34. Leading sprites are skipped first. The earlier rule, which dropped every sprite after the first over-budget one, is replaced.
- Overlap is unchanged: the lowest OAM index among drawn sprites wins.
- Not implemented: the `FirstSprite + Y` branch (OAM priority rotation, `$2103` bit 7). The `if` that selects it has not been relayed. The normal path is used.
- ASSUMPTION: snes9x's flag and budget rules match the hardware. Not checked on hardware or a test ROM.
- ASSUMPTION: the range flag counts only horizontally visible sprites, as snes9x does.

Test changes (stated):
- `slice_limit_keeps_34_slices_and_sets_time_over_on_the_next` is renamed `slice_limit_skips_leading_sprites_until_the_rest_fit`. Its 18-sprite case still gives 17 drawn, but the drawn set is now sprites 1-17, not 0-16.
- New: `off_screen_sprites_are_not_listed_and_do_not_count`, `clipped_sprites_cost_only_their_visible_slices`.
  The off-screen test first set only 40 sprites. Sprites 40-127 were zeroed (X 0, Y 0), so they were on screen and listed. The 32-and-range-flag result was correct for that OAM. The setup now places all 128 sprites off screen.

Counts at this commit: 543 Rust, 125 pytest.

## Manual joypad serial port ($4016/$4017)
Source: snes9x `S9xSetCPU` (`ppu.cpp` L1245-1250: `$4016` strobe, `$4017` writes ignored), `S9xGetCPU` (`ppu.cpp` L1603-1605), and `S9xSetJoypadLatch` / `S9xReadJOYSERn` (`controls.cpp` L2814-3000), as relayed. Not copied.
- Strobe bit 0 of `$4016` set latches the live pad words (bits 15-4). While the strobe is high, reads return bit 15 without advancing.
- Strobe clear: each read returns the next bit, B first. After 16 reads the line returns 1.
- `$4016` reads keep open bus in bits 7-2 and clear bit 1. `$4017` also sets bits 4-2 (`0x1C`).
- Bits 3-0 of the pad word read as 0 (standard pad).
- Serial reads and auto-joypad read the same live words and keep separate state.
- Multitap pads 3 and 4 are not modelled.
- ASSUMPTION: the relayed behaviour matches hardware for standard pads. Not checked on a test ROM.
- State: `SerialPads` is saved inside the `SREG` chunk. `STATE_VERSION` 22 -> 23.
Counts at this commit: 556 Rust, 125 pytest.

## Auto-read sets pad 1 to 16 reads (snes9x model)

- Change: `SerialPads::auto_read` runs from the vblank auto-joypad path.
  Pad 1's read count goes to 16 and pad 2's to 0. Both pads latch the
  live button words, and the strobe is low.
- Source: snes9x controls.cpp L3072-3073 (auto-read latches), L3102-3103
  (a connected standard pad sets read index 16), and L2823-2830 (only a
  rising edge on the latch resets the index). Relayed answer: a plain
  $4016 read with no strobe still returns 1s after auto-read.
- Evidence: scripts/gate_values.py now shows $CD = 01 on every frame in all
  four runs, and $806E publishes 0400 (Down), 1000 (Start) and 0080 (A)
  from frame 0. scripts/button_bits.py publishes each of the 12 buttons as
  its own bit in $C3 and $806E, with no other bits set.
- ASSUMPTION: auto-read happens at the start of vblank, and the latch is set
  instantly. snes9x's own timing for this is marked FIXME in its source, and
  hardware timing differs.
- Pending: an empty pad 2 should return 0 data bits, as snes9x does
  (L3135-3138). The core still returns the pad 2 word, which is 0 only
  when the frontend sends nothing for pad 2.

## Empty pad 2 reads zero data bits (snes9x model)

Spec correction, backed by snes9x (relayed, not copied):
- controls.cpp L2925: the initial bits for port 2 are (OpenBus & ~3) | 0x1C.
- controls.cpp L3061-3063: the read path's default branch (an empty slot)
  advances read_idx, then returns the bits unchanged, so bit 0 is clear.
- controls.cpp L3102-3103: a connected standard pad gets read_idx = 16 at
  auto-read.
- controls.cpp L3135-3138: an empty slot at auto-read writes 0 to $4218 and
  $421C and does not touch read_idx.

Changes:
- SerialPads gets connected: [bool; 2], default [true, false]. Pad 1 is
  connected and pad 2 is empty.
- An empty pad returns data bit 0 clear on every read. Its count still
  advances, as in the default branch above.
- auto_read sets a pad's count to 16 only when that pad is connected. Before
  this change, pad 2 was always left at 0 reads.
- set_connected(pad, bool) on SerialPads, SysRegs and Machine.
  PyMachine.set_pad_connected(pad, connected) takes 0 or 1 and raises
  ValueError otherwise.
- Connection flags are saved in the state chunk.
- STATE_VERSION 23 -> 24. Version 23 saves are rejected.
- Tests changed because pad 2 is now empty by default: port_4017_reads_pad_two
  connects pad 2 first; auto_read_sets_pad_one_to_sixteen_reads became
  auto_read_sets_pad_one_and_leaves_empty_pad_two_alone; parse_rejects_counts_past_sixteen
  writes the two new flags.

Pending from the auto-read entry above, now closed: an empty pad 2 returns 0
data bits.

Known gaps, not changed here:
- $421A/$421B (auto-read data for pad 2) still show the pad 2 button word
  when pad 2 is empty. snes9x writes 0 there (L3135-3138). The frontend keeps
  pad 2 at 0, so nothing is visible today.
- $4212 bits 0 and 6 are still always 0.

ASSUMPTION: an empty pad keeps advancing its read count. This matters only if
a pad is plugged in during a run.
ASSUMPTION: auto-read timing is unchanged from the auto-read entry.

## Window masks: TMW and TSW per layer

What changed:
- `colour.rs`: `WindowRegs` groups the window registers. `clipped_layers(x, &regs)`
  returns a bit set of the layers whose window test passes at x: BG1 `0x01`,
  BG2 `0x02`, BG3 `0x04`, OBJ `0x10`.
- `render.rs`: per pixel, the clipped set is applied to the main screen through
  TMW and to the subscreen through TSW. A clipped layer is removed from that
  screen before the front-pixel choice.
- Register storage is unchanged, so `STATE_VERSION` stays 24. `ppu_registers()`
  now reports W12SEL, W34SEL, TMW and TSW.

Bit layout used:
- Each window selector holds two bits per window: high bit enables, low bit
  inverts (as decided earlier). Window 1 is in the low two bits, window 2 two
  bits higher.
- W12SEL: BG1 in bits 3-0, BG2 in bits 7-4. W34SEL: BG3 in bits 3-0, BG4 in
  bits 7-4 (BG4 not rendered). WOBJSEL: OBJ in bits 3-0; the colour window in
  bits 7-4, unchanged.
- WBGLOG `$212A` and WOBJLOG `$212B`: two bits per layer, 0 OR, 1 AND, 2 XOR,
  3 XNOR. BG1 and OBJ use the low field; BG2 and the colour window use the next.

Evidence:
- BG1 and BG2 selector bits match the snes9x `$2123` relay (`ppu.cpp` L620-628).
- TMW and TSW bit meanings (bits 0-3 BG1-BG4, bit 4 OBJ) match the snes9x relay
  (`clip.cpp` L223-233).
- One probe frame (Super Mario World popup, window 1, BG1 and OBJ): the text
  draws in front of the sprites with TMW set. This is one frame of one game and
  is evidence only for that frame.

ASSUMPTION:
- BG3 (`$2124`) and OBJ (`$2125`) selector bit positions.
- WBGLOG and WOBJLOG logic-field positions for every layer.
- Window 2 for all layers is not exercised by any probe frame.

Tests (Rust 569 = 562 + 7; pytest 128 = 127 + 1):
- `colour.rs`: `layer_clip_follows_each_layers_selector`,
  `outside_selector_clips_where_the_window_is_not`,
  `each_layer_uses_its_own_wbglog_field`.
- `render.rs` (`window_mask_render_tests`): `object_shows_on_the_main_screen_inside_window_one_when_tmw_is_clear`,
  `object_is_hidden_on_the_main_screen_inside_window_one_when_tmw_is_set`,
  `object_is_removed_from_the_subscreen_inside_window_one_when_tsw_is_set`.
- `render.rs` (`mode7_render_tests`): `tmw_clips_the_mode7_plane_inside_window_one_only`.
- `tests/test_ppu_registers.py`: `test_window_mask_registers_are_reported`.

Not verified:
- The mode 7 plane takes the BG1 mask: it sits in layer 0's slot (`mode7_override`),
  so TMW bit 0 and the BG1 window selector clip it. One unit test; no game frame yet.
  snes9x relay (`gfx.cpp` `S9xDrawBGs` case 7; `tileimpl.h` `DrawMode7BG1_OP`
  with `BG = 0`): the plane uses `GFX.Clip[0]`, the BG1 table. The body of
  `DrawBackgroundMode7` (`gfx.cpp` ~L1688) was not read, so its clip loop is
  inferred from `DrawBackground` (partial confirmation).
- EXTBG plane (`$2133` bit 6) uses `GFX.Clip[1]` (`DrawMode7BG2_OP`, `BG = 1`).
  Not implemented in this core.
- Force-black from the colour window is unchanged by this commit.
- Window timing within a line is not modelled; the line probe shows per-line
  values only.

## Milestone 8a: mode 0 (four 2bpp BGs), BG4 window bit

### What changed

- `render.rs`: mode 0 draws BG1 to BG4 as 2bpp layers in `ORDER_MODE0` (12 steps).
- `render.rs`: `bg_layers(mode)` selects the layers for each mode. `Layer` gains `cgram_base`: BG1 0, BG2 32, BG3 64, BG4 96.
- `render.rs`: BG3-top gating (BGMODE bit 3) applies only to mode 1, through `ORDER_BG3_TOP`. Mode 0 ignores that bit.
- `render.rs`: the backdrop-only early return now applies only to modes other than 0, 1 and 7.
- `colour.rs`: BG4 window bit (`BG4_BIT`). Window selectors come from `$2124` bits 5-4 (window 1) and 7-6 (window 2). Logic field `WBGLOG` bits 7-6.
- Tests: 4 new (`mode0_render_tests` x3 in `render.rs`, `bg4_window_tests` x1 in `colour.rs`).

### Sources

- snes9x `DO_BG` (`gfx.cpp` L346-411, mode 0 at L376-381): depths and palette bases.
- snes9x `$2124` handler (`ppu.cpp` L643-655): BG3 and BG4 window bits.
- snes9x `$2105` handling (`ppu.cpp` L360-370): BG3 priority only when `$2105 & 0x0F == 0x09`.

### ASSUMPTION

- The mode 0 depth-to-`Step` mapping is derived from the relayed `DO_BG` depths. There is one source for it.
- `WBGLOG` bits 7-6 (BG4 logic field) are ASSUMPTION.

### Not verified

- No frame-dump comparison for mode 0 yet. Tests cover the layer sampling, palette bases, order and window bit only.

### Verification

- `cargo test -p sdnes-core`: 573 passed, 0 failed.
- `python -m pytest -q`: 128 passed.
- fmt and clippy clean.

## Milestone 8b: modes 3 and 4, 8bpp layers, direct colour

What changed
- Mode 3: BG1 is 8bpp (tilemap palette bits ignored), BG2 is 4bpp.
- Mode 4: BG1 is 8bpp, BG2 is 2bpp.
- Direct colour (CGWSEL bit 0) applies to 8bpp layers and, with palette 0, to the mode 7 plane.
- scaled() (brightness) rounds each channel to nearest instead of flooring.
- Comment fixes: direct colour output uses the CGRAM layout; the 8bpp plane layout is confirmed.

Sources (snes9x, relayed; not copied)
- tile.cpp case 8 (L448-456): 8bpp, PaletteShift 0, PaletteMask 0; DirectColourMode from $2130 bit 0.
- tile.cpp L82-95 (ConvertTile8): planes 0-1 at bytes 0-15, 2-3 at 16-31, 4-5 at 32-47, 6-7 at 48-63.
- gfx.cpp L146-153 (S9xBuildDirectColourMaps); tileimpl.h L118-127 (SelectPalette).
- gfx.cpp L389-407 (DO_BG calls for modes 2-5): BG1 StartPalette 0.
- globals.cpp L90-91 and L104-105 (mul_brightness rows 1 and 8): round(v * b / 15).

ASSUMPTION
- The mode 3/4 depth order (ORDER_MODE34) is derived from the relayed DO_BG depths. One source.
- The relay does not name the DO_BG parameters. Reading the 4th as hi-res (mode 5 only) and the
  5th as offset-per-tile (modes 2 and 4) is ASSUMPTION until 8c.
- Brightness rounding is checked against rows 1 and 8 only. Rows 2-7 and 9-14 are not relayed.
- Direct colour is applied before colour math and brightness (not relayed).
- snes9x bakes brightness into DirectColourMaps; this core applies scaled() to the colour word.
  Equivalence is not checked.

Not verified
- No game frame has been compared for modes 3 and 4.
- Direct colour tests use hand-built words, not a ROM.

Verification
- Chain counts for this milestone are recorded in the commit message.

## Milestone 8c: offset-per-tile and mode 2

Sources: snes9x gfx.cpp L346-372 (DO_BG offset flag), L389-411 (mode calls),
L1232-1371 (offset lookup and application), L1266 (enable mask), L271-293
(LineData stores register + 1), L1287-1291 (VOff), L1330-1345 (column),
L1240-1249 and L1285-1308 (relay Q4, table row). Relayed by the user; not copied.

Implemented:
- The table row comes from BG3VOFS alone, read per line. There is no output-line
  term and no stepping every 8 lines (relay Q4).
- Column: BG3 HOFS plus the layer's column. 8-pixel cells, or 16-pixel cells when
  BG3 uses 16x16 tiles (BGMODE bit 6).
- Enable: BG1 uses bit 13 (0x2000), BG2 bit 14 (0x4000), as 0x2000 << n.
- The leftmost column keeps the layer's own scroll for the first 8 - (hscroll & 7)
  pixels.
- The horizontal result keeps the layer's fine scroll bits.
- Mode 2: the vertical offset is the entry one row below (row delta 8).
  Mode 4: bit 15 of the entry makes it a vertical offset.
- 16x16 offset cells: 1024-pixel offset space, row shift 4 (relay Q2).
- Mode 4 wiring [opt(0, 8, 0), opt(1, 2, 0)]: BG1 8bpp and BG2 2bpp, offset on
  both, voffoff 0 (relayed mode calls, gfx.cpp L389-411).

ASSUMPTION:
- Large BG3 maps (64 wide or tall) in modes 2 and 4: the vertical lookup uses the
  same screen-block selection as the horizontal one. snes9x computes it as
  s + VOffsetOffset, which can land in a different block when the horizontal read
  crosses one. Unverified.
- The vertical cell value is used without snes9x's +1, because BG_LINE_OFFSET
  supplies the one-line shift. Unverified against a frame.
- Layer map sizes carried from 8a: bit 0 = 64 wide, bit 1 = 64 tall.

Not verified:
- Aligned frames checked so far (see Frames below). Neither proves the table
  path: Puzzle Bobble 1344 has no table effect, and Tetris 2266 has one on 9
  lines only. The render test
  mode2_offset_moves_bg1_columns_in_the_render checks the mechanism only: pixel
  (8,0) changes from 0x03E0 to 0x7C00 when BG3 has the offset entry.
- Super Bomberman 2 is not a mode 2 game.
- Frames (clock frames: frame N starts at N * 357368; frame_lines.py labels are N+1):
  Tetris Attack 2266, mode 2: the table changes BG1 only on lines 215-223
  (BG3 vscroll 32, vertical row 5, 24 cells per line). The bottom 9 rows of
  frame_dumps/aligned_2266.png were checked by eye: seamless. Weak evidence: a
  wrong table path could also look plausible over 9 lines.
  Puzzle Bobble 1344, mode 4: every row 1 entry is $A0FF (offset 255), equal to
  BG1VOFS 255, so the table changes nothing on that frame.
- Scan (scripts/opt_scan.py, every 16 frames): Tetris Attack has a table change on
  BG1 on every sampled frame from 2256 to 2320 (2240 has none): lines 215-223,
  vertical cells only, 216 per frame, no horizontal cells. Puzzle Bobble 1344-4000:
  167 sampled frames, none with a table change on BG1. Lit mode 4 covers 2583 of
  the 2657 frames in that range (line_mode_scan). Gap: no sampled mode 4 frame
  shows the table changing BG1, so the mode 4 offset path is not visibly exercised.

Spec corrections:
- The committed row term y + BG3VOFS (a6170a0) was wrong. abd6ace changes it to
  BG3VOFS alone.
- abd6ace changes two test expectations: mode2_vertical_offset_comes_from_the_row_below
  (no line argument) and horizontal_row_follows_the_output_line, renamed
  horizontal_row_follows_bg3_vscroll.

Verification:
- a6170a0: Rust 587 passed, pytest 128 passed.
- abd6ace: Rust 590 passed, pytest 128 passed.
