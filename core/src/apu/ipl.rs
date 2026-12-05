//! The boot ROM (IPL) at $FFC0-$FFFF.
//!
//! The SPC700 starts here at reset, while $F1 bit 7 is set. The routine:
//! zero-fills $01-$EF, announces itself with BBAA on ports 0 and 1, then
//! accepts blocks of code uploaded through the ports. An entry jumps to an
//! address.
//!
//! This is our own routine, written from the SPC700 instruction table. It is
//! not Nintendo's code, and no dump was copied.
//!
//! Handshake, CPU side writes and IPL echoes:
//! 1. The IPL writes $AA to port 0 and $BB to port 1, then waits for $CC on port 0.
//! 2. Block: the CPU writes the destination to ports 2-3 (low, high), $01 to
//!    port 1, then a kick to port 0. The IPL echoes the kick on port 0.
//! 3. Each data byte: the CPU writes the byte to port 1, then its index to
//!    port 0. The IPL stores it at destination + index and echoes the index.
//!    The index wraps at 256 and the page advances.
//! 4. The next kick ends the block. It is (last index + 2) | 1, which never
//!    equals the last index or the next index.
//! 5. Entry: the CPU writes the entry address to ports 2-3, $00 to port 1,
//!    then a kick. The IPL echoes the kick and jumps with A=0, X=0, Y=0,
//!    SP=$EF, P clear and C clear.
//!
//! ASSUMPTION: a block flag must be $01. The routine turns it into index 0
//! with DEC Y, so any other value starts the block at the wrong index.
//! ASSUMPTION: entry PSW is $02 only when V and H were clear at the start.
//! The routine clears P and C but not V or H, because 62 bytes of code leave
//! no room for CLRV. Reset clears V and H.

pub const IPL_BASE: u16 = 0xFFC0;
pub const IPL_LEN: usize = 64;

/// The routine and its reset vector. Every branch offset was checked by hand
/// against the addresses in the comments.
pub const IPL_ROM: [u8; IPL_LEN] = [
    // $FFC0 CLRP; MOV X,#$EF; MOV SP,X; MOV A,#$00
    0x20, 0xCD, 0xEF, 0xBD, 0xE8, 0x00, // $FFC6 zero loop: MOV (X),A; DEC X; BNE $FFC6
    0xC6, 0x1D, 0xD0, 0xFC, // $FFCA signature: MOV $F4,#$AA; MOV $F5,#$BB
    0x8F, 0xAA, 0xF4, 0x8F, 0xBB, 0xF5, // $FFD0 wait: CMP $F4,#$CC; BNE $FFD0
    0x78, 0xCC, 0xF4, 0xD0, 0xFB,
    // $FFD5 main: MOVW YA,$F6; MOVW $00,YA; MOVW YA,$F4; MOV $F4,A
    0xBA, 0xF6, 0xDA, 0x00, 0xBA, 0xF4, 0xC4, 0xF4,
    // $FFDD MOV X,A; MOV A,Y; BNE $FFE6 (block)
    // entry: MOV X,A; CLRC; JMP [!$0000+X]
    0x5D, 0xDD, 0xD0, 0x05, 0x5D, 0x60, 0x1F, 0x00, 0x00,
    // $FFE6 block: DEC Y
    // recv: CMP X,$F4; BEQ recv; CMP Y,$F4; BNE main
    0xDC, 0x3E, 0xF4, 0xF0, 0xFC, 0x7E, 0xF4, 0xD0, 0xE6,
    // $FFEF data: MOV A,$F5; MOV [$00]+Y,A; MOV $F4,Y; MOV A,Y; MOV X,A;
    // INC Y; BNE recv; INC $01; BRA recv
    0xE4, 0xF5, 0xD7, 0x00, 0xCB, 0xF4, 0xDD, 0x5D, 0xFC, 0xD0, 0xED, 0xAB, 0x01, 0x2F, 0xE9,
    // $FFFE reset vector: $FFC0
    0xC0, 0xFF,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apu::Apu;

    /// Master clocks between CPU-side actions. The SPC catches up to each one.
    const STEP: u64 = 200;
    /// Steps before a wait gives up. A stalled handshake fails instead of hanging.
    const LIMIT: u32 = 20_000;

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

    /// Waits for the IPL's BBAA announcement.
    fn wait_for_signature(apu: &mut Apu, now: &mut u64) {
        wait_for(apu, now, 0, 0xAA);
        wait_for(apu, now, 1, 0xBB);
    }

    /// Uploads one block and returns the kick for the next one.
    fn upload_block(apu: &mut Apu, now: &mut u64, kick: u8, dest: u16, data: &[u8]) -> u8 {
        let [lo, hi] = dest.to_le_bytes();
        send(apu, now, 2, lo);
        send(apu, now, 3, hi);
        send(apu, now, 1, 0x01);
        send(apu, now, 0, kick);
        wait_for(apu, now, 0, kick);
        let mut index: u8 = 0;
        for &byte in data {
            send(apu, now, 1, byte);
            send(apu, now, 0, index);
            wait_for(apu, now, 0, index);
            index = index.wrapping_add(1);
        }
        // The last index is index - 1, so the next kick is (last + 2) | 1.
        index.wrapping_add(1) | 1
    }

    /// Sends an entry. The IPL echoes the kick, then jumps to `entry`.
    fn send_entry(apu: &mut Apu, now: &mut u64, kick: u8, entry: u16) {
        let [lo, hi] = entry.to_le_bytes();
        send(apu, now, 2, lo);
        send(apu, now, 3, hi);
        send(apu, now, 1, 0x00);
        send(apu, now, 0, kick);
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
    fn a_block_is_stored_and_the_entry_runs_with_the_documented_registers() {
        let mut apu = Apu::new();
        let mut now = 0;
        wait_for_signature(&mut apu, &mut now);
        // MOV $F4,#$77 at $0200. Its effect shows on port 0 after the entry.
        let code = [0x8F, 0x77, 0xF4];
        let kick = upload_block(&mut apu, &mut now, 0xCC, 0x0200, &code);
        assert_eq!(kick, 0x05); // last index 2: (2 + 2) | 1
        assert_eq!(apu.spc_read(0x0200), 0x8F);
        assert_eq!(apu.spc_read(0x0201), 0x77);
        assert_eq!(apu.spc_read(0x0202), 0xF4);
        send_entry(&mut apu, &mut now, kick, 0x0200);
        wait_for(&mut apu, &mut now, 0, 0x77);
        assert_eq!((apu.cpu.a, apu.cpu.x, apu.cpu.y), (0, 0, 0));
        assert_eq!(apu.cpu.sp, 0xEF);
        assert_eq!(apu.cpu.psw, 0x02);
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
        upload_block(&mut apu, &mut now, 0xCC, 0x0300, &data);
        assert_eq!(apu.spc_read(0x0300), 0x5A); // n = 0
        assert_eq!(apu.spc_read(0x03FF), 0xA5); // n = 255
        assert_eq!(apu.spc_read(0x0400), 0x5A); // n = 256: next page, index 0
        assert_eq!(apu.spc_read(0x0401), 0x5B); // n = 257
    }
}
