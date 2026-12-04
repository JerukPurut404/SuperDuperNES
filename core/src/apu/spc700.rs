//! SPC700 core: registers, PSW, addressing, and the opcodes in this slice.
//!
//! The core owns no memory. Every read and write goes through `SpcBus`, so the
//! same code runs against the real APU (wired in A2) and against a flat test RAM.
//!
//! Cycle counts come from the Clk column of the reference. With TEST ($F0) at its
//! power-on value $0A the RAM and I/O wait states are zero, so that column is the
//! full cost of each instruction.

mod alu;
/// The SPC700's view of memory. Later slices add read side effects (timer outputs).
pub trait SpcBus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);
}

pub const FLAG_N: u8 = 0x80;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_P: u8 = 0x20;
pub const FLAG_B: u8 = 0x10;
pub const FLAG_H: u8 = 0x08;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_C: u8 = 0x01;

/// An opcode this slice does not implement. PC is left at the opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unimplemented {
    pub opcode: u8,
    pub address: u16,
}

/// SPC700 registers. PSW is one byte and is the only copy of the flags.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Spc700 {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub psw: u8,
}

impl Spc700 {
    /// Zeroes every register, then loads PC from the reset vector at $FFFE.
    /// ASSUMPTION: the reference gives no power-on register values, so zero is used.
    pub fn reset(&mut self, bus: &mut dyn SpcBus) {
        *self = Self::default();
        let lo = bus.read(0xFFFE);
        let hi = bus.read(0xFFFF);
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    fn fetch(&mut self, bus: &mut dyn SpcBus) -> u8 {
        let value = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        value
    }

    fn fetch16(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let lo = self.fetch(bus);
        let hi = self.fetch(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn flag(&self, bit: u8) -> bool {
        (self.psw & bit) != 0
    }

    fn set_flag(&mut self, bit: u8, on: bool) {
        if on {
            self.psw |= bit;
        } else {
            self.psw &= !bit;
        }
    }

    fn set_nz(&mut self, value: u8) {
        self.set_flag(FLAG_N, (value & 0x80) != 0);
        self.set_flag(FLAG_Z, value == 0);
    }

    fn set_nz16(&mut self, value: u16) {
        self.set_flag(FLAG_N, (value & 0x8000) != 0);
        self.set_flag(FLAG_Z, value == 0);
    }

    /// YA: Y is the high byte, A the low byte.
    fn set_ya(&mut self, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        self.a = lo;
        self.y = hi;
    }

    fn load_a(&mut self, value: u8) {
        self.a = value;
        self.set_nz(value);
    }

    fn load_x(&mut self, value: u8) {
        self.x = value;
        self.set_nz(value);
    }

    fn load_y(&mut self, value: u8) {
        self.y = value;
        self.set_nz(value);
    }

    fn push(&mut self, bus: &mut dyn SpcBus, value: u8) {
        bus.write(0x0100 | u16::from(self.sp), value);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pull(&mut self, bus: &mut dyn SpcBus) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x0100 | u16::from(self.sp))
    }

    /// $0000, or $0100 when P is set.
    fn dp_base(&self) -> u16 {
        if self.flag(FLAG_P) {
            0x0100
        } else {
            0x0000
        }
    }

    /// dp: the operand byte aa, in the direct page.
    fn dp(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let aa = self.fetch(bus);
        self.dp_base() | u16::from(aa)
    }

    /// dp+X: wraps inside the direct page.
    fn dp_x(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let aa = self.fetch(bus);
        self.dp_base() | u16::from(aa.wrapping_add(self.x))
    }

    /// dp+Y: wraps inside the direct page.
    fn dp_y(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let aa = self.fetch(bus);
        self.dp_base() | u16::from(aa.wrapping_add(self.y))
    }

    /// !abs+X: wraps at 16 bits, not inside the page.
    fn abs_x(&mut self, bus: &mut dyn SpcBus) -> u16 {
        self.fetch16(bus).wrapping_add(u16::from(self.x))
    }

    /// !abs+Y: wraps at 16 bits, not inside the page.
    fn abs_y(&mut self, bus: &mut dyn SpcBus) -> u16 {
        self.fetch16(bus).wrapping_add(u16::from(self.y))
    }

    /// (X): the byte at X in the direct page. Fetches no operand.
    fn ind_x(&self) -> u16 {
        self.dp_base() | u16::from(self.x)
    }

    /// A 16-bit pointer stored at aa in the direct page, read low byte first.
    /// ASSUMPTION: the high byte address wraps inside the page.
    fn dp_word(&self, bus: &mut dyn SpcBus, aa: u8) -> u16 {
        let lo = bus.read(self.dp_base() | u16::from(aa));
        let hi = bus.read(self.dp_base() | u16::from(aa.wrapping_add(1)));
        u16::from_le_bytes([lo, hi])
    }

    /// [dp]+Y: pointer at aa, plus Y.
    fn dp_ptr_y(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let aa = self.fetch(bus);
        let base = self.dp_word(bus, aa);
        base.wrapping_add(u16::from(self.y))
    }

    /// [dp+X]: pointer at aa+X, wrapping inside the page.
    fn dp_ptr_x(&mut self, bus: &mut dyn SpcBus) -> u16 {
        let aa = self.fetch(bus).wrapping_add(self.x);
        self.dp_word(bus, aa)
    }

    /// Runs one instruction and returns its cycle count.
    /// On an unimplemented opcode, PC is restored to that opcode.
    pub fn step(&mut self, bus: &mut dyn SpcBus) -> Result<u8, Unimplemented> {
        let address = self.pc;
        let opcode = self.fetch(bus);
        let cycles = match opcode {
            0x00 => 2, // NOP

            // Register moves
            0xE8 => {
                let v = self.fetch(bus);
                self.load_a(v);
                2
            }
            0xCD => {
                let v = self.fetch(bus);
                self.load_x(v);
                2
            }
            0x8D => {
                let v = self.fetch(bus);
                self.load_y(v);
                2
            }
            0x7D => {
                let v = self.x;
                self.load_a(v);
                2
            }
            0x5D => {
                let v = self.a;
                self.load_x(v);
                2
            }
            0xDD => {
                let v = self.y;
                self.load_a(v);
                2
            }
            0xFD => {
                let v = self.a;
                self.load_y(v);
                2
            }
            0x9D => {
                let v = self.sp;
                self.load_x(v);
                2
            }
            0xBD => {
                self.sp = self.x;
                2
            }

            // Loads
            0xE4 => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.load_a(v);
                3
            }
            0xF4 => {
                let addr = self.dp_x(bus);
                let v = bus.read(addr);
                self.load_a(v);
                4
            }
            0xE5 => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.load_a(v);
                4
            }
            0xF5 => {
                let addr = self.abs_x(bus);
                let v = bus.read(addr);
                self.load_a(v);
                5
            }
            0xF6 => {
                let addr = self.abs_y(bus);
                let v = bus.read(addr);
                self.load_a(v);
                5
            }
            0xE6 => {
                let addr = self.ind_x();
                let v = bus.read(addr);
                self.load_a(v);
                3
            }
            0xBF => {
                let addr = self.ind_x();
                let v = bus.read(addr);
                self.load_a(v);
                self.x = self.x.wrapping_add(1);
                4
            }
            0xF7 => {
                let addr = self.dp_ptr_y(bus);
                let v = bus.read(addr);
                self.load_a(v);
                6
            }
            0xE7 => {
                let addr = self.dp_ptr_x(bus);
                let v = bus.read(addr);
                self.load_a(v);
                6
            }
            0xF8 => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.load_x(v);
                3
            }
            0xF9 => {
                let addr = self.dp_y(bus);
                let v = bus.read(addr);
                self.load_x(v);
                4
            }
            0xE9 => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.load_x(v);
                4
            }
            0xEB => {
                let addr = self.dp(bus);
                let v = bus.read(addr);
                self.load_y(v);
                3
            }
            0xFB => {
                let addr = self.dp_x(bus);
                let v = bus.read(addr);
                self.load_y(v);
                4
            }
            0xEC => {
                let addr = self.fetch16(bus);
                let v = bus.read(addr);
                self.load_y(v);
                4
            }
            0xBA => {
                let aa = self.fetch(bus);
                let v = self.dp_word(bus, aa);
                self.set_ya(v);
                self.set_nz16(v);
                5
            }

            // Stores (no flags change)
            0x8F => {
                let imm = self.fetch(bus);
                let addr = self.dp(bus);
                bus.write(addr, imm);
                5
            }
            0xFA => {
                let src = self.dp(bus);
                let dst = self.dp(bus);
                let v = bus.read(src);
                bus.write(dst, v);
                5
            }
            0xC4 => {
                let addr = self.dp(bus);
                bus.write(addr, self.a);
                4
            }
            0xD8 => {
                let addr = self.dp(bus);
                bus.write(addr, self.x);
                4
            }
            0xCB => {
                let addr = self.dp(bus);
                bus.write(addr, self.y);
                4
            }
            0xD4 => {
                let addr = self.dp_x(bus);
                bus.write(addr, self.a);
                5
            }
            0xDB => {
                let addr = self.dp_x(bus);
                bus.write(addr, self.y);
                5
            }
            0xD9 => {
                let addr = self.dp_y(bus);
                bus.write(addr, self.x);
                5
            }
            0xC5 => {
                let addr = self.fetch16(bus);
                bus.write(addr, self.a);
                5
            }
            0xC9 => {
                let addr = self.fetch16(bus);
                bus.write(addr, self.x);
                5
            }
            0xCC => {
                let addr = self.fetch16(bus);
                bus.write(addr, self.y);
                5
            }
            0xD5 => {
                let addr = self.abs_x(bus);
                bus.write(addr, self.a);
                6
            }
            0xD6 => {
                let addr = self.abs_y(bus);
                bus.write(addr, self.a);
                6
            }
            0xAF => {
                let addr = self.ind_x();
                bus.write(addr, self.a);
                self.x = self.x.wrapping_add(1);
                4
            }
            0xC6 => {
                let addr = self.ind_x();
                bus.write(addr, self.a);
                4
            }
            0xD7 => {
                let addr = self.dp_ptr_y(bus);
                bus.write(addr, self.a);
                7
            }
            0xC7 => {
                let addr = self.dp_ptr_x(bus);
                bus.write(addr, self.a);
                7
            }
            0xDA => {
                // Low byte first; the high byte is at aa+1 inside the page.
                let aa = self.fetch(bus);
                let base = self.dp_base();
                bus.write(base | u16::from(aa), self.a);
                bus.write(base | u16::from(aa.wrapping_add(1)), self.y);
                5
            }

            // Stack
            0x2D => {
                let v = self.a;
                self.push(bus, v);
                4
            }
            0x4D => {
                let v = self.x;
                self.push(bus, v);
                4
            }
            0x6D => {
                let v = self.y;
                self.push(bus, v);
                4
            }
            0x0D => {
                let v = self.psw;
                self.push(bus, v);
                4
            }
            0xAE => {
                self.a = self.pull(bus);
                4
            }
            0xCE => {
                self.x = self.pull(bus);
                4
            }
            0xEE => {
                self.y = self.pull(bus);
                4
            }
            0x8E => {
                self.psw = self.pull(bus);
                4
            }

            // PSW flags
            0x20 => {
                self.psw &= !FLAG_P;
                2
            }
            0x40 => {
                self.psw |= FLAG_P;
                2
            }
            0x60 => {
                self.psw &= !FLAG_C;
                2
            }
            0x80 => {
                self.psw |= FLAG_C;
                2
            }
            0xED => {
                self.psw ^= FLAG_C;
                3
            }
            0xE0 => {
                self.psw &= !(FLAG_V | FLAG_H);
                2
            }
            0xA0 => {
                self.psw |= FLAG_I;
                3
            }
            0xC0 => {
                self.psw &= !FLAG_I;
                3
            }

            _ => match self.alu_family(bus, opcode) {
                Some(cycles) => cycles,
                None => {
                    self.pc = address;
                    return Err(Unimplemented { opcode, address });
                }
            },
        };
        Ok(cycles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat 64 KB RAM. No ports, no side effects.
    struct FlatRam {
        bytes: Vec<u8>,
    }

    impl FlatRam {
        fn zeroed() -> Self {
            FlatRam {
                bytes: vec![0; 0x1_0000],
            }
        }

        fn put(&mut self, addr: u16, data: &[u8]) {
            let start = usize::from(addr);
            self.bytes[start..start + data.len()].copy_from_slice(data);
        }

        fn at(&self, addr: u16) -> u8 {
            self.bytes[usize::from(addr)]
        }
    }

    impl SpcBus for FlatRam {
        fn read(&mut self, addr: u16) -> u8 {
            self.bytes[usize::from(addr)]
        }

        fn write(&mut self, addr: u16, value: u8) {
            self.bytes[usize::from(addr)] = value;
        }
    }

    /// Places `code` at $0200 and runs one instruction there.
    fn run(cpu: &mut Spc700, ram: &mut FlatRam, code: &[u8]) -> u8 {
        ram.put(0x0200, code);
        cpu.pc = 0x0200;
        cpu.step(ram)
            .expect("opcode should be implemented in this slice")
    }

    #[test]
    fn implemented_opcodes_are_exactly_the_ones_listed() {
        const IMPLEMENTED: &[u8] = &[
            0x00, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0B, 0x0C, 0x0D, 0x0E, 0x14, 0x15, 0x16,
            0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x20, 0x24, 0x25, 0x26, 0x27, 0x28,
            0x29, 0x2B, 0x2C, 0x2D, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D,
            0x3E, 0x40, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4B, 0x4C, 0x4D, 0x4E, 0x54, 0x55,
            0x56, 0x57, 0x58, 0x59, 0x5A, 0x5B, 0x5C, 0x5D, 0x5E, 0x60, 0x64, 0x65, 0x66, 0x67,
            0x68, 0x69, 0x6B, 0x6C, 0x6D, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x7B, 0x7C,
            0x7D, 0x7E, 0x80, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8B, 0x8C, 0x8D, 0x8E, 0x8F,
            0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9D, 0x9E, 0x9F, 0xA0, 0xA4,
            0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF, 0xB4, 0xB5, 0xB6, 0xB7,
            0xB8, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8,
            0xC9, 0xCB, 0xCC, 0xCD, 0xCE, 0xCF, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xDB,
            0xDC, 0xDD, 0xDF, 0xE0, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEB, 0xEC, 0xED, 0xEE,
            0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA, 0xFB, 0xFC, 0xFD,
        ];
        assert_eq!(IMPLEMENTED.len(), 178);
        for opcode in 0..=255u8 {
            let mut cpu = Spc700::default();
            let mut ram = FlatRam::zeroed();
            ram.put(0x0200, &[opcode, 0x00, 0x00]);
            cpu.pc = 0x0200;
            let result = cpu.step(&mut ram);
            assert_eq!(
                result.is_ok(),
                IMPLEMENTED.contains(&opcode),
                "opcode ${opcode:02X}"
            );
        }
    }

    #[test]
    fn mov_a_immediate_sets_flags_and_costs_two() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        let cycles = run(&mut cpu, &mut ram, &[0xE8, 0x80]);
        assert_eq!((cpu.a, cycles, cpu.pc), (0x80, 2, 0x0202));
        assert!(cpu.flag(FLAG_N));
        assert!(!cpu.flag(FLAG_Z));
    }

    #[test]
    fn direct_page_follows_the_p_flag() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0010, &[0x11]);
        ram.put(0x0110, &[0x22]);

        let cycles = run(&mut cpu, &mut ram, &[0xE4, 0x10]);
        assert_eq!((cpu.a, cycles), (0x11, 3));

        cpu.psw |= FLAG_P;
        run(&mut cpu, &mut ram, &[0xE4, 0x10]);
        assert_eq!(cpu.a, 0x22);
    }

    #[test]
    fn indexed_direct_wraps_inside_the_page() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.x = 0x10;
        ram.put(0x0008, &[0x77]);
        // $F8 + $10 = $108, which wraps to $08 inside page 0.
        let cycles = run(&mut cpu, &mut ram, &[0xF4, 0xF8]);
        assert_eq!((cpu.a, cycles), (0x77, 4));
    }

    #[test]
    fn absolute_indexed_does_not_wrap_the_page() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.x = 0x01;
        ram.put(0x1300, &[0x99]);
        let cycles = run(&mut cpu, &mut ram, &[0xF5, 0xFF, 0x12]);
        assert_eq!((cpu.a, cycles), (0x99, 5));
    }

    #[test]
    fn indirect_x_load_post_increments_x() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.x = 0x05;
        ram.put(0x0005, &[0x33]);
        let cycles = run(&mut cpu, &mut ram, &[0xBF]);
        assert_eq!((cpu.a, cpu.x, cycles), (0x33, 0x06, 4));
    }

    #[test]
    fn double_indirect_indexed_adds_y_after_the_pointer() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.y = 0x04;
        ram.put(0x0010, &[0x00, 0x30]);
        ram.put(0x3004, &[0xAB]);
        let cycles = run(&mut cpu, &mut ram, &[0xF7, 0x10]);
        assert_eq!((cpu.a, cycles), (0xAB, 6));
    }

    #[test]
    fn indexed_double_indirect_adds_x_before_the_pointer() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.x = 0x02;
        ram.put(0x0022, &[0x00, 0x40]);
        ram.put(0x4000, &[0x5C]);
        let cycles = run(&mut cpu, &mut ram, &[0xE7, 0x20]);
        assert_eq!((cpu.a, cycles), (0x5C, 6));
    }

    #[test]
    fn pointer_high_byte_wraps_inside_the_page() {
        // ASSUMPTION: see dp_word. Pointer at $FF: low byte at $00FF, high byte at $0000.
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x00FF, &[0x10]);
        ram.put(0x0000, &[0x20]);
        ram.put(0x2010, &[0x6A]);
        run(&mut cpu, &mut ram, &[0xF7, 0xFF]);
        assert_eq!(cpu.a, 0x6A);
    }

    #[test]
    fn mov_dp_dp_reads_the_source_byte_first() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0x0020, &[0x6E]);
        let cycles = run(&mut cpu, &mut ram, &[0xFA, 0x20, 0x30]);
        assert_eq!((ram.at(0x0030), cycles), (0x6E, 5));
        assert_eq!(cpu.psw, 0, "MOV dp,dp does not touch flags");
    }

    #[test]
    fn store_immediate_takes_the_immediate_before_the_address() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        let cycles = run(&mut cpu, &mut ram, &[0x8F, 0x9C, 0x40]);
        assert_eq!((ram.at(0x0040), cycles), (0x9C, 5));
    }

    #[test]
    fn movw_round_trips_through_the_direct_page() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.a = 0x34;
        cpu.y = 0x12;
        let store = run(&mut cpu, &mut ram, &[0xDA, 0x50]);
        assert_eq!(store, 5);
        assert_eq!((ram.at(0x0050), ram.at(0x0051)), (0x34, 0x12));

        cpu.a = 0;
        cpu.y = 0;
        let load = run(&mut cpu, &mut ram, &[0xBA, 0x50]);
        assert_eq!(load, 5);
        assert_eq!((cpu.a, cpu.y), (0x34, 0x12));
        assert!(!cpu.flag(FLAG_N));
        assert!(!cpu.flag(FLAG_Z));
    }

    #[test]
    fn push_and_pop_use_page_one() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEF;
        cpu.a = 0x5A;
        assert_eq!(run(&mut cpu, &mut ram, &[0x2D]), 4);
        assert_eq!((ram.at(0x01EF), cpu.sp), (0x5A, 0xEE));

        cpu.a = 0;
        assert_eq!(run(&mut cpu, &mut ram, &[0xAE]), 4);
        assert_eq!((cpu.a, cpu.sp), (0x5A, 0xEF));
    }

    #[test]
    fn pop_psw_restores_every_flag() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEE;
        ram.put(0x01EF, &[0xFF]);
        assert_eq!(run(&mut cpu, &mut ram, &[0x8E]), 4);
        assert_eq!(cpu.psw, 0xFF);
    }

    #[test]
    fn push_psw_stores_the_flags() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.sp = 0xEF;
        cpu.psw = 0x82;
        assert_eq!(run(&mut cpu, &mut ram, &[0x0D]), 4);
        assert_eq!(ram.at(0x01EF), 0x82);
    }

    #[test]
    fn psw_flag_instructions_change_only_their_bits() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();

        cpu.psw = 0xFF;
        assert_eq!(run(&mut cpu, &mut ram, &[0xE0]), 2);
        assert_eq!(cpu.psw, 0xB7, "CLRV clears V and H only");

        cpu.psw = 0;
        run(&mut cpu, &mut ram, &[0x40]);
        assert!(cpu.flag(FLAG_P), "SETP");
        run(&mut cpu, &mut ram, &[0x20]);
        assert!(!cpu.flag(FLAG_P), "CLRP");

        assert_eq!(run(&mut cpu, &mut ram, &[0xA0]), 3);
        assert!(cpu.flag(FLAG_I), "EI");
        run(&mut cpu, &mut ram, &[0xC0]);
        assert!(!cpu.flag(FLAG_I), "DI");

        run(&mut cpu, &mut ram, &[0x80]);
        assert!(cpu.flag(FLAG_C), "SETC");
        run(&mut cpu, &mut ram, &[0xED]);
        assert!(!cpu.flag(FLAG_C), "NOTC");
        run(&mut cpu, &mut ram, &[0x60]);
        assert!(!cpu.flag(FLAG_C), "CLRC");
    }

    #[test]
    fn nop_costs_two_and_changes_nothing_else() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        let cycles = run(&mut cpu, &mut ram, &[0x00]);
        assert_eq!((cycles, cpu.pc, cpu.psw), (2, 0x0201, 0));
    }

    #[test]
    fn unimplemented_opcode_reports_itself_and_keeps_pc() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        cpu.pc = 0x0200;
        ram.put(0x0200, &[0x0F]); // BRK: a later slice
        let err = cpu.step(&mut ram).unwrap_err();
        assert_eq!(
            err,
            Unimplemented {
                opcode: 0x0F,
                address: 0x0200
            }
        );
        assert_eq!(cpu.pc, 0x0200);
    }

    #[test]
    fn reset_loads_pc_from_the_vector() {
        let mut cpu = Spc700::default();
        let mut ram = FlatRam::zeroed();
        ram.put(0xFFFE, &[0x34, 0x12]);
        cpu.reset(&mut ram);
        assert_eq!(cpu.pc, 0x1234);
    }
}
