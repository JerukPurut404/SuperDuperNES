//! The boot ROM (IPL) at $FFC0-$FFFF.
//!
//! The SPC700 starts here at reset, while $F1 bit 7 is set. The routine clears
//! the low direct page, announces itself, and then accepts blocks of code
//! through ports 0-3. A block with flag 0 is an entry: the routine jumps to its
//! destination.
//!
//! This is our own routine, written from the SPC700 instruction table. It is
//! not Nintendo's code, and no dump was copied.
//!
//! Protocol. The CPU writes; the IPL echoes on port 0.
//! 1. Announce: the IPL writes $AA to port 0 and $BB to port 1, then waits for
//!    exactly $CC on port 0. Other values are ignored. This happens once.
//! 2. Header: the CPU writes the destination low byte to port 2, the high byte
//!    to port 3, the flag to port 1, then the kick to port 0. The IPL reads
//!    them and echoes the kick on port 0.
//! 3. Entry (flag 0): the IPL jumps to the destination with A = X = Y = 0 and
//!    SP = $EF. N = 0 and Z = 1 from the MOV X,A that tests the flag.
//! 4. Data (flag nonzero): the counter Y starts at 0. The IPL waits until port 0
//!    holds 0. Then for each byte, when port 0 equals Y it reads port 1, echoes
//!    Y on port 0, stores the byte at destination + Y, and increments Y. Y wraps
//!    at 256 and the page in $01 advances.
//! 5. Block end: when port 0 is 1 to 128 ahead of Y, modulo 256, the block ends
//!    and the IPL reads the next header. A port 0 value behind Y is not an
//!    error; the IPL keeps waiting.
//! 6. The routine never returns to header reading in the middle of a block.
//!
//! Limit: a data block must hold at least one byte. A zero-length block would
//! wait forever for counter 0.
//!
//! ASSUMPTION: 8F takes its immediate byte first, then its direct-page byte.
//! The relayed reference disassembly shows `8f aa f4` for `MOV $F4,#$AA`, and
//! spc700.rs decodes it that way.
//! ASSUMPTION: the block end is decided by one read of port 0 at $FFE9. The
//! reference routine reads port 0 again before deciding. The two differ only if
//! port 0 changes between the reads.
//! ASSUMPTION: entry carry is whatever the last compare left. P is cleared by
//! CLRP at the start. N and Z at entry are as stated in item 3.

pub const IPL_BASE: u16 = 0xFFC0;
pub const IPL_LEN: usize = 64;

/// The routine (62 bytes) and its reset vector (2 bytes). Each branch offset
/// was checked by hand against the address of the next instruction.
pub const IPL_ROM: [u8; IPL_LEN] = [
    // $FFC0 CLRP
    0x20, // $FFC1 MOV X,#$EF; $FFC3 MOV SP,X; $FFC4 MOV A,#$00
    0xCD, 0xEF, 0xBD, 0xE8, 0x00, // $FFC6 zero: MOV (X),A; $FFC7 DEC X; $FFC8 BNE $FFC6
    0xC6, 0x1D, 0xD0, 0xFC, // $FFCA MOV $F4,#$AA; $FFCD MOV $F5,#$BB
    0x8F, 0xAA, 0xF4, 0x8F, 0xBB, 0xF5,
    // $FFD0 MOV X,#$CC; $FFD2 kick: CMP X,$F4; $FFD4 BNE $FFD2
    0xCD, 0xCC, 0x3E, 0xF4, 0xD0, 0xFC,
    // $FFD6 header: MOVW YA,$F6; MOVW $00,YA; MOVW YA,$F4; MOV $F4,A (echo kick)
    0xBA, 0xF6, 0xDA, 0x00, 0xBA, 0xF4, 0xC4, 0xF4,
    // $FFDE MOV A,Y; $FFDF MOV X,A; $FFE0 BNE $FFE5 (flag nonzero: data)
    0xDD, 0x5D, 0xD0, 0x03, // $FFE2 entry: JMP [!$0000+X]
    0x1F, 0x00, 0x00, // $FFE5 data: MOV Y,$F4; $FFE7 BNE $FFE5 (wait for counter 0)
    0xEB, 0xF4, 0xD0, 0xFC, // $FFE9 byte: CMP Y,$F4; $FFEB BNE $FFFA (mismatch)
    0x7E, 0xF4, 0xD0, 0x0D,
    // $FFED MOV A,$F5; $FFEF MOV $F4,Y (echo); $FFF1 MOV [$00]+Y,A; $FFF3 INC Y
    0xE4, 0xF5, 0xCB, 0xF4, 0xD7, 0x00, 0xFC,
    // $FFF4 BNE $FFE9 (no wrap); $FFF6 INC $01 (page); $FFF8 BRA $FFE9
    0xD0, 0xF3, 0xAB, 0x01, 0x2F, 0xEF,
    // $FFFA mismatch: BPL $FFE9 (counter behind Y: keep waiting)
    0x10, 0xED, // $FFFC counter ahead of Y: BRA $FFD6 (block end: next header)
    0x2F, 0xD8, // $FFFE reset vector: $FFC0
    0xC0, 0xFF,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apu::Apu;

    /// Master clocks between CPU-side actions. The SPC catches up to each one.
    const STEP: u64 = 200;
    /// Polls before a wait gives up. A stalled handshake fails instead of hanging.
    const LIMIT: u32 = 20_000;

    /// PSW bits the tests check. Local constants, so this file does not depend
    /// on the private flags in spc700.rs.
    const PSW_N: u8 = 0x80;
    const PSW_P: u8 = 0x20;
    const PSW_Z: u8 = 0x02;

    /// Polls port `port` (0-3) from the CPU side until it holds `value`.
    fn wait_for(apu: &mut Apu, now: &mut u64, port: usize, value: u8) {
        for _ in 0..LIMIT {
            *now += STEP;
            if apu.cpu_read(port, *now) == value {
                return;
            }
        }
        panic!("port {port} never showed {value:#04X}");
    }

    /// Writes port `port` (0-3) from the CPU side.
    fn send(apu: &mut Apu, now: &mut u64, port: usize, value: u8) {
        *now += STEP;
        apu.cpu_write(port, value, *now);
    }

    /// Lets the SPC run for `steps` polls without the CPU changing anything.
    fn run_for(apu: &mut Apu, now: &mut u64, steps: u32) {
        for _ in 0..steps {
            *now += STEP;
            apu.cpu_read(0, *now);
        }
    }

    /// Waits for the IPL's $AA/$BB announcement.
    fn wait_for_signature(apu: &mut Apu, now: &mut u64) {
        wait_for(apu, now, 0, 0xAA);
        wait_for(apu, now, 1, 0xBB);
    }

    /// Writes a header and waits for the IPL to echo the kick.
    fn send_header(apu: &mut Apu, now: &mut u64, kick: u8, dest: u16, flag: u8) {
        let [lo, hi] = dest.to_le_bytes();
        send(apu, now, 2, lo);
        send(apu, now, 3, hi);
        send(apu, now, 1, flag);
        send(apu, now, 0, kick);
        wait_for(apu, now, 0, kick);
    }

    /// Uploads one data block and returns the kick for the next header.
    fn upload_block(
        apu: &mut Apu,
        now: &mut u64,
        kick: u8,
        dest: u16,
        flag: u8,
        data: &[u8],
    ) -> u8 {
        send_header(apu, now, kick, dest, flag);
        let mut index: u8 = 0;
        for &byte in data {
            send(apu, now, 1, byte);
            send(apu, now, 0, index);
            wait_for(apu, now, 0, index);
            index = index.wrapping_add(1);
        }
        // The IPL echoes an index before the store that follows it, as the
        // reference does. Run the SPC a few polls so the last byte is in RAM
        // before the caller reads it.
        run_for(apu, now, 10);
        index.wrapping_add(1) | 1
    }

    /// Uploads one byte to $0200 with the header and counter 0, so the IPL
    /// expects counter 1 next.
    fn one_byte_in(apu: &mut Apu, now: &mut u64) {
        send_header(apu, now, 0xCC, 0x0200, 0x01);
        send(apu, now, 1, 0x11);
        send(apu, now, 0, 0);
        wait_for(apu, now, 0, 0);
    }

    #[test]
    fn reset_vector_points_at_the_routine() {
        assert_eq!(IPL_ROM[0x3E], 0xC0);
        assert_eq!(IPL_ROM[0x3F], 0xFF);
    }

    #[test]
    fn zero_fill_clears_low_ram_but_not_address_zero() {
        let mut apu = Apu::new();
        apu.spc_write(0x0000, 0x77);
        apu.spc_write(0x0001, 0x88);
        apu.spc_write(0x0050, 0xAA);
        apu.spc_write(0x00EF, 0xBB);
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        assert_eq!(apu.spc_read(0x0000), 0x77);
        assert_eq!(apu.spc_read(0x0001), 0x00);
        assert_eq!(apu.spc_read(0x0050), 0x00);
        assert_eq!(apu.spc_read(0x00EF), 0x00);
    }

    #[test]
    fn only_cc_starts_a_header() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        for wrong in [0x00, 0x01, 0xCD] {
            send(&mut apu, &mut now, 0, wrong);
            run_for(&mut apu, &mut now, 500);
            // No echo: port 0 still shows the announcement.
            assert_eq!(apu.cpu_read(0, now), 0xAA);
        }
        // $CC is accepted, and the header echoes it.
        send_header(&mut apu, &mut now, 0xCC, 0x0200, 0x01);
    }

    #[test]
    fn a_block_is_stored_and_the_entry_runs_with_the_documented_registers() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        // MOV $F4,#$77 at $0200. Its effect shows on port 0 after the entry.
        let code = [0x8F, 0x77, 0xF4];
        let kick = upload_block(&mut apu, &mut now, 0xCC, 0x0200, 0x01, &code);
        assert_eq!(kick, 0x05); // three bytes: index 3, (3 + 1) | 1
        assert_eq!(apu.spc_read(0x0200), 0x8F);
        assert_eq!(apu.spc_read(0x0201), 0x77);
        assert_eq!(apu.spc_read(0x0202), 0xF4);
        send_header(&mut apu, &mut now, kick, 0x0200, 0x00);
        wait_for(&mut apu, &mut now, 0, 0x77);
        assert_eq!((apu.cpu.a, apu.cpu.x, apu.cpu.y), (0, 0, 0));
        assert_eq!(apu.cpu.sp, 0xEF);
        assert_eq!(apu.cpu.psw & PSW_Z, PSW_Z);
        assert_eq!(apu.cpu.psw & PSW_N, 0);
        assert_eq!(apu.cpu.psw & PSW_P, 0);
        assert!(!apu.cpu.halted);
    }

    #[test]
    fn the_index_wraps_and_the_page_advances() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        // 258 bytes, so the index wraps once. Byte n is n XOR $5A, so no byte
        // matches the zero RAM it overwrites.
        let data: Vec<u8> = (0..258u32).map(|n| (n as u8) ^ 0x5A).collect();
        upload_block(&mut apu, &mut now, 0xCC, 0x0300, 0x01, &data);
        assert_eq!(apu.spc_read(0x0300), 0x5A); // n = 0
        assert_eq!(apu.spc_read(0x03FF), 0xA5); // n = 255
        assert_eq!(apu.spc_read(0x0400), 0x5A); // n = 256: next page, index 0
        assert_eq!(apu.spc_read(0x0401), 0x5B); // n = 257
    }

    #[test]
    fn a_flag_other_than_one_is_data_and_stores_from_counter_zero() {
        let mut apu = Apu::new();
        let mut now = 0;
        apu.spc_write(0x5800, 0x77);
        wait_for_signature(&mut apu, &mut now);
        // Flag $FF is nonzero, so this is data. Counter 0 stores $00 at $5800.
        upload_block(&mut apu, &mut now, 0xCC, 0x5800, 0xFF, &[0x00, 0x5A]);
        assert_eq!(apu.spc_read(0x5800), 0x00);
        assert_eq!(apu.spc_read(0x5801), 0x5A);
    }

    #[test]
    fn a_counter_behind_y_keeps_waiting_and_stores_nothing() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        one_byte_in(&mut apu, &mut now);
        // Y is 1, and port 0 holds 0, which is behind it. The IPL must keep
        // waiting, so the byte offered now is not stored.
        send(&mut apu, &mut now, 1, 0x55);
        run_for(&mut apu, &mut now, 2000);
        assert_ne!(apu.spc_read(0x0201), 0x55);
        // Counter 1 arrives, and the same block continues with this byte.
        send(&mut apu, &mut now, 1, 0x5A);
        send(&mut apu, &mut now, 0, 1);
        wait_for(&mut apu, &mut now, 0, 1);
        run_for(&mut apu, &mut now, 10);
        assert_eq!(apu.spc_read(0x0200), 0x11);
        assert_eq!(apu.spc_read(0x0201), 0x5A);
    }

    #[test]
    fn a_kick_128_ahead_of_y_ends_the_block() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        one_byte_in(&mut apu, &mut now);
        // Y is 1. Kick 129 is 128 ahead of it, the last value that ends a block.
        // The next header then echoes 129.
        send_header(&mut apu, &mut now, 129, 0x0300, 0x01);
    }

    #[test]
    fn a_kick_129_ahead_of_y_keeps_waiting() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        one_byte_in(&mut apu, &mut now);
        // Kick 130 is 129 ahead of Y = 1, one past the window. The IPL must not
        // treat it as a header, so it is never echoed.
        send(&mut apu, &mut now, 2, 0x00);
        send(&mut apu, &mut now, 3, 0x03);
        send(&mut apu, &mut now, 1, 0x01);
        send(&mut apu, &mut now, 0, 130);
        run_for(&mut apu, &mut now, 2000);
        assert_ne!(apu.cpu_read(0, now), 130);
    }
}
