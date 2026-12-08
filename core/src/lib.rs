//! SuperDuperNES core.
//!
//! Rules for this crate:
//! - No filesystem, threads, wall-clock time, or printing in emulation code.
//! - All machine state is plain numbers and fixed-size or growable byte storage.
//! - The public API uses only integers, bools, and byte slices/vectors.

pub mod apu;
pub mod bus;
pub mod cpu;
pub mod dma;
pub mod frame;
pub mod hdma;
pub mod joypad;
pub mod machine;
pub mod ppu;
pub mod scheduler;
pub mod state;
pub mod sysregs;

pub use machine::Machine;
