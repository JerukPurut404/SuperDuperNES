//! Interrupts, halts, and returns.
//!
//! Software: BRK ($00), COP ($02), RTI ($40).
//! Halts: WAI ($CB) waits for an interrupt. STP ($DB) stops until reset.
//! Hardware: `take_pending_interrupt` takes a latched NMI or an unmasked IRQ
//! at each instruction boundary. Its entry sequence is shared with BRK and COP.
//!
//! Vectors live in bank 0. These values are from memory of the W65C816S
//! datasheet. Verify them before milestone 4:
//!   native:    COP $FFE4, BRK $FFE6, NMI $FFEA, IRQ $FFEE
//!   emulation: NMI $FFFA, COP $FFF4, IRQ and BRK $FFFE
//!
//! ASSUMPTION: every fetch, push, pull, and vector read is one costed access.
//! A hardware entry starts with two internal cycles. WAI and STP each cost two
//! internal cycles. A halted processor idles one internal cycle per step.

use crate::machine::Machine;

const NATIVE_COP: u32 = 0x00_FFE4;
const NATIVE_BRK: u32 = 0x00_FFE6;
const NATIVE_NMI: u32 = 0x00_FFEA;
const NATIVE_IRQ: u32 = 0x00_FFEE;
const EMULATION_COP: u32 = 0x00_FFF4;
const EMULATION_NMI: u32 = 0x00_FFFA;
const EMULATION_IRQ_BRK: u32 = 0x00_FFFE;

/// Bit 4 of P: X in native mode, B (break) in emulation mode.
const BREAK_BIT: u8 = 0x10;

impl Machine {
    pub(super) fn brk(&mut self) {
        self.software_interrupt(NATIVE_BRK, EMULATION_IRQ_BRK);
    }

    pub(super) fn cop(&mut self) {
        self.software_interrupt(NATIVE_COP, EMULATION_COP);
    }

    /// RTI: pull P, then PC, then PB (native mode only).
    pub(super) fn rti(&mut self) {
        // ASSUMPTION: two internal cycles before the first pull.
        self.internal_cycle();
        self.internal_cycle();
        let p = self.pull_stack_byte();
        self.cpu.regs.set_p(p);
        let lo = self.pull_stack_byte();
        let hi = self.pull_stack_byte();
        self.cpu.regs.pc = u16::from_le_bytes([lo, hi]);
        if !self.cpu.regs.flag_e {
            let pb = self.pull_stack_byte();
            self.cpu.regs.pb = pb;
        }
    }

    /// WAI: halt until an interrupt is latched. The step loop does the waiting.
    pub(super) fn wai(&mut self) {
        // ASSUMPTION: two internal cycles before the processor halts.
        self.internal_cycle();
        self.internal_cycle();
        self.cpu.waiting = true;
    }

    /// STP: halt until reset. Interrupts do not wake a stopped processor.
    pub(super) fn stp(&mut self) {
        // ASSUMPTION: two internal cycles before the processor stops.
        self.internal_cycle();
        self.internal_cycle();
        self.cpu.stopped = true;
    }

    /// Takes a latched NMI, or an IRQ if I is clear. Returns true if it took one.
    /// Called at the instruction boundary, before the next opcode fetch.
    pub(super) fn take_pending_interrupt(&mut self) -> bool {
        if self.cpu.nmi_pending {
            self.cpu.nmi_pending = false;
            self.enter_interrupt(NATIVE_NMI, EMULATION_NMI, false);
            return true;
        }
        if self.cpu.irq_pending && !self.cpu.regs.flag_i {
            self.cpu.irq_pending = false;
            self.enter_interrupt(NATIVE_IRQ, EMULATION_IRQ_BRK, false);
            return true;
        }
        false
    }

    /// BRK and COP fetch a signature byte, which the return address skips.
    fn software_interrupt(&mut self, native_vector: u32, emulation_vector: u32) {
        self.fetch8();
        self.enter_interrupt(native_vector, emulation_vector, true);
    }

    /// Shared entry sequence. `software` is true for BRK and COP. Those set the
    /// B bit in the pushed P in emulation mode. Hardware interrupts clear it.
    fn enter_interrupt(&mut self, native_vector: u32, emulation_vector: u32, software: bool) {
        if !software {
            // ASSUMPTION: a hardware entry spends two internal cycles before its pushes.
            self.internal_cycle();
            self.internal_cycle();
        }
        let native = !self.cpu.regs.flag_e;
        if native {
            let pb = self.cpu.regs.pb;
            self.push_stack_byte(pb);
        }
        let [lo, hi] = self.cpu.regs.pc.to_le_bytes();
        self.push_stack_byte(hi);
        self.push_stack_byte(lo);
        let mut p = self.cpu.regs.get_p();
        if !native {
            p = if software {
                p | BREAK_BIT
            } else {
                p & !BREAK_BIT
            };
        }
        self.push_stack_byte(p);
        self.cpu.regs.flag_i = true;
        self.cpu.regs.flag_d = false;
        self.cpu.regs.pb = 0;
        let vector = if native {
            native_vector
        } else {
            emulation_vector
        };
        self.cpu.regs.pc = self.read16(vector);
    }

    /// Push one byte at SP, then move SP down. SP stays in page 1 in emulation mode.
    fn push_stack_byte(&mut self, value: u8) {
        let sp = self.cpu.regs.sp;
        self.write(u32::from(sp), value);
        self.cpu.regs.set_sp(sp.wrapping_sub(1));
    }

    /// Move SP up, then read the byte there.
    fn pull_stack_byte(&mut self) -> u8 {
        let sp = self.cpu.regs.sp.wrapping_add(1);
        self.cpu.regs.set_sp(sp);
        let addr = u32::from(self.cpu.regs.sp);
        self.read(addr)
    }
}

#[cfg(test)]
mod tests {
    use crate::machine::Machine;
    use crate::scheduler::EventKind;

    const PROGRAM: u32 = 0x7E_4000;

    /// 32 KB ROM with seven vectors, and `code` in WRAM at PROGRAM.
    /// Setup writes cost clock, so the clock is reset at the end.
    fn setup(code: &[u8]) -> Machine {
        let mut rom = vec![0u8; 0x8000];
        let vectors: [(usize, u16); 7] = [
            (0x7FE4, 0x9000), // native COP
            (0x7FE6, 0x9100), // native BRK
            (0x7FEA, 0x9600), // native NMI
            (0x7FEE, 0x9400), // native IRQ
            (0x7FF4, 0x9200), // emulation COP
            (0x7FFA, 0x9500), // emulation NMI
            (0x7FFE, 0x9300), // emulation IRQ and BRK
        ];
        for (at, target) in vectors {
            rom[at..at + 2].copy_from_slice(&target.to_le_bytes());
        }
        let mut m = Machine::new();
        m.bus.load_rom(&rom);
        for (i, byte) in code.iter().enumerate() {
            m.write(PROGRAM + i as u32, *byte);
        }
        m.cpu.regs.pb = 0x7E;
        m.cpu.regs.pc = 0x4000;
        m.bus.clock = 0;
        m
    }

    #[test]
    fn brk_native_pushes_pb_pc_and_p_then_jumps_through_ffe6() {
        let mut m = setup(&[0x00, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_d = true;
        m.cpu.regs.flag_i = false;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x9100);
        assert_eq!(m.cpu.regs.pb, 0x00);
        assert!(m.cpu.regs.flag_i);
        assert!(!m.cpu.regs.flag_d);
        assert_eq!(m.cpu.regs.sp, 0x01FB);
        assert_eq!(m.bus.peek(0x0001FF), 0x7E); // PB
        assert_eq!(m.bus.peek(0x0001FE), 0x40); // return PC high ($4002)
        assert_eq!(m.bus.peek(0x0001FD), 0x02); // return PC low
        assert_ne!(m.bus.peek(0x0001FC) & 0x08, 0); // pushed P kept D
        assert_eq!(m.bus.clock, 64); // ASSUMPTION: 8 accesses of 8
    }

    #[test]
    fn brk_emulation_pushes_pc_and_p_with_break_bit_and_uses_fffe() {
        let mut m = setup(&[0x00, 0xEA]); // power-on is emulation mode
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x9300);
        assert_eq!(m.cpu.regs.pb, 0x00);
        assert_eq!(m.cpu.regs.sp, 0x01FC);
        assert_eq!(m.bus.peek(0x0001FF), 0x40);
        assert_eq!(m.bus.peek(0x0001FE), 0x02);
        assert_ne!(m.bus.peek(0x0001FD) & 0x10, 0); // B bit set
        assert_eq!(m.bus.clock, 56); // ASSUMPTION: 7 accesses of 8
    }

    #[test]
    fn cop_uses_its_own_vector_in_each_mode() {
        let mut native = setup(&[0x02, 0xEA]);
        native.cpu.regs.flag_e = false;
        native.step().unwrap();
        assert_eq!(native.cpu.regs.pc, 0x9000);

        let mut emulation = setup(&[0x02, 0xEA]);
        emulation.step().unwrap();
        assert_eq!(emulation.cpu.regs.pc, 0x9200);
    }

    #[test]
    fn rti_native_pulls_p_pc_and_pb() {
        let mut m = setup(&[0x40]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.sp = 0x01FB;
        m.write(0x0001FC, 0x01); // P: carry
        m.write(0x0001FD, 0x34); // PC low
        m.write(0x0001FE, 0x12); // PC high
        m.write(0x0001FF, 0x7F); // PB
        m.bus.clock = 0;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x1234);
        assert_eq!(m.cpu.regs.pb, 0x7F);
        assert!(m.cpu.regs.flag_c);
        assert_eq!(m.cpu.regs.sp, 0x01FF);
        assert_eq!(m.bus.clock, 56); // ASSUMPTION: 7 accesses of 8
    }

    #[test]
    fn rti_emulation_pulls_p_and_pc_but_leaves_pb_alone() {
        let mut m = setup(&[0x40]);
        m.cpu.regs.sp = 0x01FC;
        m.write(0x0001FD, 0x00); // P
        m.write(0x0001FE, 0x34); // PC low
        m.write(0x0001FF, 0x12); // PC high
        m.bus.clock = 0;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x1234);
        assert_eq!(m.cpu.regs.pb, 0x7E);
        assert_eq!(m.cpu.regs.sp, 0x01FF);
        assert_eq!(m.bus.clock, 48); // ASSUMPTION: 6 accesses of 8
    }

    #[test]
    fn irq_is_masked_while_i_is_set() {
        let mut m = setup(&[0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_i = true;
        m.cpu.irq_pending = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x4001); // the NOP ran
        assert!(m.cpu.irq_pending); // still latched for later
    }

    #[test]
    fn irq_scheduled_during_an_instruction_is_taken_at_the_next_boundary() {
        let mut m = setup(&[0xEA, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_i = false;
        m.scheduler.schedule(0, EventKind::Irq);
        m.step().unwrap(); // the NOP's fetch fires the event; the NOP still runs
        assert_eq!(m.cpu.regs.pc, 0x4001);
        m.step().unwrap(); // the boundary check takes the IRQ
        assert_eq!(m.cpu.regs.pc, 0x9400);
    }

    #[test]
    fn nmi_is_taken_even_when_i_is_set() {
        let mut m = setup(&[0xEA, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_i = true;
        m.scheduler.schedule(0, EventKind::Nmi);
        m.step().unwrap();
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x9600);
        assert!(!m.cpu.nmi_pending);
    }

    #[test]
    fn wai_resumes_on_irq_even_when_masked_and_does_not_take_it() {
        let mut m = setup(&[0xCB, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_i = true;
        m.scheduler.schedule(40, EventKind::Irq);
        m.step().unwrap(); // WAI
        assert!(m.cpu.waiting);
        for _ in 0..10 {
            if !m.cpu.waiting {
                break;
            }
            m.step().unwrap();
        }
        assert!(!m.cpu.waiting);
        assert_eq!(m.cpu.regs.pc, 0x4002); // the NOP after WAI ran
        assert!(m.cpu.irq_pending); // masked, so still latched
    }

    #[test]
    fn wai_wakes_into_the_irq_when_unmasked() {
        let mut m = setup(&[0xCB, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.cpu.regs.flag_i = false;
        m.scheduler.schedule(40, EventKind::Irq);
        m.step().unwrap(); // WAI
        for _ in 0..10 {
            if !m.cpu.waiting {
                break;
            }
            m.step().unwrap();
        }
        assert!(!m.cpu.waiting);
        assert_eq!(m.cpu.regs.pc, 0x9400);
    }

    #[test]
    fn stp_stops_everything_including_nmi() {
        let mut m = setup(&[0xDB, 0xEA]);
        m.cpu.regs.flag_e = false;
        m.step().unwrap();
        assert!(m.cpu.stopped);
        m.scheduler.schedule(0, EventKind::Nmi); // fires during an idle cycle
        for _ in 0..5 {
            m.step().unwrap();
        }
        assert_eq!(m.cpu.regs.pc, 0x4001);
        assert!(m.cpu.stopped);
        assert!(m.cpu.nmi_pending); // latched but never taken
    }

    #[test]
    fn hardware_irq_clears_the_break_bit_in_emulation() {
        let mut m = setup(&[0xEA]); // emulation mode
        m.cpu.regs.flag_i = false;
        m.cpu.irq_pending = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x9300);
        assert_eq!(m.bus.peek(0x0001FD) & 0x10, 0);
    }

    #[test]
    fn nmi_in_emulation_uses_fffa() {
        let mut m = setup(&[0xEA]);
        m.cpu.nmi_pending = true;
        m.step().unwrap();
        assert_eq!(m.cpu.regs.pc, 0x9500);
    }
}
