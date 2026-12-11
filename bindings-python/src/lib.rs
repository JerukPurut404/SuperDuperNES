// PyO3 0.22's #[pymethods] macro generates PyErr -> PyErr conversions for
// every method returning PyResult. Clippy reports them at our signatures,
// but we did not write them. Allowed for this crate only; sdnes-core stays
// fully strict.
#![allow(clippy::useless_conversion)]

use pyo3::exceptions::{PyNotImplementedError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};
use sdnes_core::ppu::render::{FB_HEIGHT, FB_WIDTH};
use sdnes_core::scheduler::EventKind;
use sdnes_core::Machine;

/// Turns a Python event argument into an EventKind.
/// Accepts a name ("scanline", "hblank", "vblank", "nmi", "irq")
/// or the number used by the integer interface (0 to 4).
fn parse_event_kind(obj: &Bound<'_, PyAny>) -> PyResult<EventKind> {
    if let Ok(name) = obj.extract::<String>() {
        return match name.as_str() {
            "scanline" => Ok(EventKind::ScanlineStart),
            "hblank" => Ok(EventKind::Hblank),
            "vblank" => Ok(EventKind::Vblank),
            "nmi" => Ok(EventKind::Nmi),
            "irq" => Ok(EventKind::Irq),
            other => Err(PyValueError::new_err(format!(
                "unknown event name {other:?}"
            ))),
        };
    }
    let number: u8 = obj.extract()?;
    EventKind::from_u8(number)
        .ok_or_else(|| PyValueError::new_err(format!("unknown event kind {number}")))
}

/// PPU registers reported by `ppu_registers()`.
const PPU_REGISTER_LIST: &[(&str, u16)] = &[
    ("INIDISP", 0x2100),
    ("OBJSEL", 0x2101),
    ("BGMODE", 0x2105),
    ("MOSAIC", 0x2106),
    ("BG1SC", 0x2107),
    ("BG2SC", 0x2108),
    ("BG3SC", 0x2109),
    ("BG4SC", 0x210A),
    ("BG12NBA", 0x210B),
    ("BG34NBA", 0x210C),
    ("TM", 0x212C),
    ("TS", 0x212D),
    ("CGWSEL", 0x2130),
    ("CGADSUB", 0x2131),
    ("COLDATA", 0x2132),
    ("SETINI", 0x2133),
    ("WOBJSEL", 0x2125),
    ("WH0", 0x2126),
    ("WH1", 0x2127),
    ("WH2", 0x2128),
    ("WH3", 0x2129),
    ("WBGLOG", 0x212A),
    ("WOBJLOG", 0x212B),
    ("W12SEL", 0x2123),
    ("W34SEL", 0x2124),
    ("TMW", 0x212E),
    ("TSW", 0x212F),
];

#[pyclass(name = "Machine")]
pub struct PyMachine {
    inner: Machine,
}

#[pymethods]
impl PyMachine {
    #[new]
    #[pyo3(signature = (rom=None))]
    fn new(rom: Option<&[u8]>) -> Self {
        let mut inner = Machine::new();
        if let Some(image) = rom {
            inner.load_rom(image);
        }
        Self { inner }
    }

    fn load_rom(&mut self, image: &[u8]) {
        self.inner.load_rom(image);
    }

    fn rom_size(&self) -> usize {
        self.inner.bus.rom_len()
    }

    /// Cartridge header chosen at load time (LoROM at $7FC0 or HiROM at $FFC0).
    /// Returns None if neither candidate header scores as plausible.
    /// `map` is "lorom" or "hirom"; `checksum_ok` reports the checksum pair.
    fn rom_info<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(h) = self.inner.bus.cart_header() else {
            return Ok(None);
        };
        let map = match h.map_kind {
            sdnes_core::bus::map::MapKind::LoRom => "lorom",
            sdnes_core::bus::map::MapKind::HiRom => "hirom",
        };
        let d = PyDict::new_bound(py);
        d.set_item(
            "title",
            String::from_utf8_lossy(&h.title).trim_end().to_string(),
        )?;
        d.set_item("map", map)?;
        d.set_item("map_mode", h.map_mode)?;
        d.set_item("chipset", h.chipset)?;
        d.set_item("rom_size", h.rom_size_bytes)?;
        d.set_item("sram_size", h.sram_size_bytes)?;
        d.set_item("fast_rom", h.fast_rom)?;
        d.set_item("reset_vector", h.reset_vector)?;
        d.set_item("checksum_ok", h.checksum_ok)?;
        Ok(Some(d))
    }

    /// CPU-style read: costs master-clock cycles.
    fn read(&mut self, addr: u32) -> u8 {
        self.inner.bus.read(addr)
    }

    /// Side-effect-free read.
    fn peek(&self, addr: u32) -> u8 {
        self.inner.bus.peek(addr)
    }

    /// $420C as last written: the HDMA enable mask. Read-only.
    fn hdma_enable(&self) -> u8 {
        self.inner.bus.dma.hdmaen
    }
    /// Channels whose HDMA table is still running this frame. Read-only.
    fn hdma_running(&self) -> u8 {
        self.inner.bus.dma.hdma_running
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.inner.write(addr, value);
    }

    fn clock(&self) -> u64 {
        self.inner.clock()
    }

    /// Run one instruction. Returns the master cycles it took.
    /// Raises NotImplementedError for opcodes that are not written yet.
    fn step(&mut self) -> PyResult<u64> {
        let before = self.inner.clock();
        self.inner.step().map_err(|e| {
            PyNotImplementedError::new_err(format!(
                "opcode ${:02X} at ${:06X} is not implemented yet",
                e.opcode, e.address
            ))
        })?;
        Ok(self.inner.clock() - before)
    }

    /// Runs until the master clock reaches `target`. Returns the clocks run.
    fn run_until(&mut self, target: u64) -> PyResult<u64> {
        self.inner.run_until(target).map_err(|e| {
            PyNotImplementedError::new_err(format!(
                "opcode ${:02X} at ${:06X} is not implemented yet",
                e.opcode, e.address
            ))
        })
    }

    /// Schedule an event at a master-clock time.
    /// `kind` is a name ("scanline", "hblank", "vblank", "nmi", "irq")
    /// or a number (0 scanline, 1 hblank, 2 vblank, 3 nmi, 4 irq).
    fn schedule(&mut self, at: u64, kind: &Bound<'_, PyAny>) -> PyResult<()> {
        let kind = parse_event_kind(kind)?;
        self.inner.scheduler.schedule(at, kind);
        Ok(())
    }

    /// Returns a list of (scheduled_time, kind) for events that fired.
    fn idle(&mut self, cycles: u64) -> Vec<(u64, u8)> {
        self.inner
            .idle(cycles)
            .into_iter()
            .map(|(at, kind)| (at, kind as u8))
            .collect()
    }

    fn cpu_state<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let r = self.inner.cpu.regs;
        let d = PyDict::new_bound(py);
        d.set_item("c", r.c)?;
        d.set_item("a", r.a())?;
        d.set_item("b", r.b())?;
        d.set_item("x", r.x)?;
        d.set_item("y", r.y)?;
        d.set_item("sp", r.sp)?;
        d.set_item("dp", r.dp)?;
        d.set_item("pc", r.pc)?;
        d.set_item("pb", r.pb)?;
        d.set_item("db", r.db)?;
        d.set_item("p", r.get_p())?;
        d.set_item("e", r.flag_e)?;
        d.set_item("clock", self.inner.clock())?;
        Ok(d)
    }

    fn save_state<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, &self.inner.save_state())
    }

    // Copy of cartridge SRAM. Write it to a .srm file to keep saves between runs.
    fn sram<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, self.inner.bus.sram())
    }

    /// Restores cartridge SRAM. The length must match the header's SRAM size.
    fn load_sram(&mut self, data: &[u8]) -> PyResult<()> {
        if self.inner.bus.load_sram(data) {
            Ok(())
        } else {
            Err(PyValueError::new_err(format!(
                "SRAM is {} bytes; got {}",
                self.inner.bus.sram().len(),
                data.len()
            )))
        }
    }

    /// VRAM contents, 64 KB. Used by tests and debugging.
    fn vram<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, self.inner.bus.ppu.vram())
    }

    /// CGRAM contents, 512 bytes: 256 colours, two bytes each.
    fn cgram<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, self.inner.bus.ppu.cgram())
    }

    /// OAM contents, 544 bytes.
    fn oam<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, self.inner.bus.ppu.oam())
    }

    /// PPU registers for debugging, as a dict. Read-only: no state changes.
    /// Keys are register names ($2100-$2133) and "scroll" (BG1HOFS to BG4VOFS).
    fn ppu_registers<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let ppu = &self.inner.bus.ppu;
        let d = PyDict::new_bound(py);
        for &(name, addr) in PPU_REGISTER_LIST {
            d.set_item(name, ppu.register(addr))?;
        }
        d.set_item("scroll", ppu.scroll_values().to_vec())?;
        Ok(d)
    }
    /// The last rendered picture: 512 x 224 BGR555 words, little-endian.
    /// 256-wide modes are pixel-doubled. Size: fb_size().
    /// Rows past the drawn lines stay black.
    fn get_framebuffer<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new_bound(py, self.inner.bus.ppu.framebuffer())
    }

    /// Framebuffer size as (width, height). Fixed at 512 x 224 for milestone 8d.
    fn fb_size(&self) -> (usize, usize) {
        (FB_WIDTH, FB_HEIGHT)
    }

    /// Starts the scanline and frame clock. Call once after load_rom.
    fn start_video(&mut self) {
        self.inner.start_video();
    }

    /// SPC700-side read of ARAM or the $F0-$FF page. Does not advance the SPC clock.
    fn apu_spc_read(&self, addr: u16) -> u8 {
        self.inner.bus.apu.spc_read(addr)
    }

    /// SPC700-side write of ARAM or the $F0-$FF page. Does not advance the SPC clock.
    fn apu_spc_write(&mut self, addr: u16, value: u8) {
        self.inner.bus.apu.spc_write(addr, value);
    }

    /// SPC700 cycles as of the last catch-up (a CPU port access or a scanline start).
    fn apu_spc_cycles(&self) -> u64 {
        self.inner.bus.apu.spc_cycles()
    }
    /// SPC700 registers as of the last catch-up. Read-only; does not advance the SPC.
    fn apu_spc_regs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let r = self.inner.bus.apu.spc_registers();
        let d = PyDict::new_bound(py);
        d.set_item("a", r.a)?;
        d.set_item("x", r.x)?;
        d.set_item("y", r.y)?;
        d.set_item("sp", r.sp)?;
        d.set_item("pc", r.pc)?;
        d.set_item("psw", r.psw)?;
        d.set_item("halted", r.halted)?;
        Ok(d)
    }

    /// Drains queued stereo output as planar little-endian i16: all left
    /// samples, then all right samples. 32 kHz; 4 bytes per frame.
    fn get_audio<'py>(&mut self, py: Python<'py>) -> Bound<'py, PyBytes> {
        let planar = self.inner.bus.apu.take_audio();
        PyBytes::new_bound(py, &planar)
    }

    /// Frames dropped because the audio queue overflowed.
    fn audio_dropped(&self) -> u64 {
        self.inner.bus.apu.audio_dropped()
    }

    fn set_pad_connected(&mut self, pad: usize, connected: bool) -> PyResult<()> {
        if self.inner.set_pad_connected(pad, connected) {
            Ok(())
        } else {
            Err(PyValueError::new_err(format!(
                "serial pad must be 0 or 1; got {pad}"
            )))
        }
    }

    fn set_buttons(&mut self, pad: usize, bits: u16) -> PyResult<()> {
        if self.inner.set_buttons(pad, bits) {
            Ok(())
        } else {
            Err(pyo3::exceptions::PyValueError::new_err(format!(
                "controller index must be 0-3; got {pad}"
            )))
        }
    }

    fn load_state(&mut self, data: &[u8]) -> PyResult<()> {
        self.inner
            .load_state(data)
            .map_err(|e| PyValueError::new_err(format!("invalid save state: {e:?}")))
    }
}

#[pymodule]
fn sdnes(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyMachine>()?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
