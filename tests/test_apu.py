"""APU tests: port latches, ARAM, DSP ports, the SPC clock, the IPL boot
routine, and SPC700 halts.

After reset the SPC700 starts at $FFC0 in the IPL boot ROM. Tests that need
their own code clear $F1 bit 7 first (which unmaps the IPL) and place the
code at $FFC0. The boot protocol test drives the upload from the CPU side
through $2140-$2143. The SPC side is driven through apu_spc_read and
apu_spc_write.
"""
import sdnes

ROM_SIZE = 0x8000
LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS
SPC_NUMERATOR = 5632          # ASSUMPTION: from memory, see RUST-NOTES.md
MASTER_DENOMINATOR = 118_125  # ASSUMPTION: from memory, see RUST-NOTES.md
MAX_INSTRUCTION_CYCLES = 12   # DIV, the longest opcode in the reference tables

IPL_FIRST = 0xFFC0
CONTROL = 0xF1

STEP = 200       # master clocks between polls of a CPU port
LIMIT = 20_000   # polls before a wait is declared stuck


def make_rom():
    """32 KB LoROM. The reset vector points at a JMP that spins at $8000."""
    rom = bytearray(ROM_SIZE)
    rom[0:3] = bytes([0x4C, 0x00, 0x80])        # JMP $8000
    rom[0x7FD5] = 0x20                          # map mode: LoROM, slow
    rom[0x7FD7] = 0x05                          # ROM size code: 32 KB
    rom[0x7FDC:0x7FDE] = bytes([0x00, 0x00])    # checksum complement
    rom[0x7FDE:0x7FE0] = bytes([0xFF, 0xFF])    # checksum
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])    # reset vector -> $8000
    return bytes(rom)


def unmap_ipl(m):
    """Clear $F1 bit 7 so $FFC0-$FFFF is plain RAM again."""
    m.apu_spc_write(CONTROL, 0x00)


def wait_for(m, port, value):
    """Poll CPU port `port` until it reads `value`. Fails if it never does.
    Time passes between polls, because the SPC only runs when a port is touched
    or the clock moves."""
    for _ in range(LIMIT):
        if m.read(0x2140 + port) == value:
            return
        m.idle(STEP)
    raise AssertionError(f"port {port} never showed {value:#04x}")


def send(m, port, value):
    m.write(0x2140 + port, value)


def wait_for_signature(m):
    wait_for(m, 0, 0xAA)
    wait_for(m, 1, 0xBB)


def settle(m):
    """Let the SPC finish the store that follows its last echo. Each port read
    catches the SPC up, so these polls run it forward."""
    for _ in range(10):
        m.idle(STEP)
        m.read(0x2140)


def upload_block(m, kick, dest, data):
    """CPU side of one block of the boot protocol. Returns the next kick."""
    send(m, 2, dest & 0xFF)
    send(m, 3, dest >> 8)
    send(m, 1, 0x01)
    send(m, 0, kick)
    wait_for(m, 0, kick)
    index = 0
    for byte in data:
        send(m, 1, byte)
        send(m, 0, index)
        wait_for(m, 0, index)
        index = (index + 1) & 0xFF
    settle(m)
    return ((index + 1) & 0xFF) | 1

def send_entry(m, kick, entry):
    """CPU side of the entry step: flag 0, then the kick."""
    send(m, 2, entry & 0xFF)
    send(m, 3, entry >> 8)
    send(m, 1, 0x00)
    send(m, 0, kick)


def test_cpu_writes_reach_the_spc_side():
    m = sdnes.Machine(make_rom())
    m.write(0x2140, 0x11)
    assert m.apu_spc_read(0xF4) == 0x11


def test_spc_writes_reach_the_cpu_side():
    m = sdnes.Machine(make_rom())
    m.apu_spc_write(0xF5, 0x22)
    assert m.read(0x2141) == 0x22


def test_each_port_keeps_its_own_latch():
    m = sdnes.Machine(make_rom())
    for i in range(4):
        m.write(0x2140 + i, 0x10 + i)
        m.apu_spc_write(0xF4 + i, 0x20 + i)
    for i in range(4):
        assert m.apu_spc_read(0xF4 + i) == 0x10 + i
        assert m.read(0x2140 + i) == 0x20 + i


def test_aram_and_dsp_ports_store_values():
    m = sdnes.Machine(make_rom())
    cells = [(0x0000, 0x01), (0x0200, 0x02), (0xEFFF, 0x03),
             (0xF000, 0x04), (0xFFBF, 0x05)]
    for addr, value in cells:
        m.apu_spc_write(addr, value)
    for addr, value in cells:
        assert m.apu_spc_read(addr) == value
    m.apu_spc_write(0xF2, 0x0C)   # select DSP register $0C
    m.apu_spc_write(0xF3, 0x7F)
    m.apu_spc_write(0xF2, 0x1C)   # select DSP register $1C
    m.apu_spc_write(0xF3, 0x55)
    m.apu_spc_write(0xF2, 0x0C)
    assert m.apu_spc_read(0xF3) == 0x7F
    m.apu_spc_write(0xF2, 0x1C)
    assert m.apu_spc_read(0xF3) == 0x55


def test_spc_clock_follows_the_master_clock():
    m = sdnes.Machine(make_rom())
    m.start_video()
    m.run_until(m.clock() + FRAME_CLOCKS)
    m.read(0x2140)  # a CPU port access catches the SPC clock up to now
    owed = m.clock() * SPC_NUMERATOR // MASTER_DENOMINATOR
    cycles = m.apu_spc_cycles()
    # Whole instructions: the SPC may run up to 11 cycles past the owed time.
    assert owed <= cycles < owed + MAX_INSTRUCTION_CYCLES
    # One frame is about 17,038 SPC cycles; run_until may overshoot a few clocks.
    assert abs(cycles - 17038) <= 10


def test_apu_state_survives_a_save_state():
    rom = make_rom()
    m = sdnes.Machine(rom)
    m.write(0x2140, 0x5A)
    m.apu_spc_write(0xF5, 0x3C)
    m.apu_spc_write(0x0200, 0xAB)
    state = m.save_state()
    restored = sdnes.Machine(rom)
    restored.load_state(state)
    assert restored.apu_spc_read(0xF4) == 0x5A
    assert restored.read(0x2141) == 0x3C
    assert restored.apu_spc_read(0x0200) == 0xAB


def test_ipl_is_mapped_at_reset_and_unmaps_when_bit_7_clears():
    m = sdnes.Machine(make_rom())
    assert m.apu_spc_read(IPL_FIRST) == 0x20   # CLRP: the first IPL byte
    assert m.apu_spc_read(0xFFFE) == 0xC0      # reset vector, low byte
    assert m.apu_spc_read(0xFFFF) == 0xFF
    m.apu_spc_write(0xFFC0, 0x99)              # writes still go to RAM
    assert m.apu_spc_read(IPL_FIRST) == 0x20   # reads still show the ROM
    unmap_ipl(m)
    assert m.apu_spc_read(IPL_FIRST) == 0x99


def test_a_block_is_uploaded_over_the_ports_and_the_entry_runs():
    m = sdnes.Machine(make_rom())
    wait_for_signature(m)
    program = [0x8F, 0x77, 0xF4]               # MOV $F4,#$77
    kick = upload_block(m, 0xCC, 0x0200, program)
    assert kick == 0x05
    assert [m.apu_spc_read(0x0200 + i) for i in range(3)] == program
    send_entry(m, kick, 0x0200)
    wait_for(m, 0, 0x77)                       # the entry program ran


def test_the_index_wraps_and_the_page_advances():
    m = sdnes.Machine(make_rom())
    wait_for_signature(m)
    data = [(n & 0xFF) ^ 0x5A for n in range(258)]
    upload_block(m, 0xCC, 0x0300, data)
    assert m.apu_spc_read(0x0300) == 0x5A
    assert m.apu_spc_read(0x03FF) == 0xA5
    assert m.apu_spc_read(0x0400) == 0x5A
    assert m.apu_spc_read(0x0401) == 0x5B


def test_sleep_halts_the_spc_and_survives_a_save():
    # Program at $FFC0 once the IPL is unmapped: SLEEP, then MOV A,#$55 and
    # MOV $F4,A. If the SPC ran the MOVs, the CPU would read $55 on port $2140.
    m = sdnes.Machine(make_rom())
    unmap_ipl(m)
    m.apu_spc_write(0xFFC0, 0xEF)   # SLEEP
    m.apu_spc_write(0xFFC1, 0xE8)   # MOV A,#$55
    m.apu_spc_write(0xFFC2, 0x55)
    m.apu_spc_write(0xFFC3, 0xC4)   # MOV $F4,A
    m.apu_spc_write(0xFFC4, 0xF4)
    m.idle(1000)                    # 47 SPC cycles owed
    assert m.read(0x2140) == 0
    restored = sdnes.Machine(make_rom())
    restored.load_state(m.save_state())
    restored.idle(5000)
    assert restored.read(0x2140) == 0, "the halt must survive a save and load"


def test_the_same_program_without_sleep_writes_the_port():
    # Positive control for the test above: without SLEEP the MOVs run, so the
    # halt test passes only because SLEEP stopped them.
    m = sdnes.Machine(make_rom())
    unmap_ipl(m)
    m.apu_spc_write(0xFFC0, 0xE8)   # MOV A,#$55
    m.apu_spc_write(0xFFC1, 0x55)
    m.apu_spc_write(0xFFC2, 0xC4)   # MOV $F4,A
    m.apu_spc_write(0xFFC3, 0xF4)
    m.idle(1000)
    assert m.read(0x2140) == 0x55


def test_timer_two_ticks_every_sixteen_spc_cycles():
    # $F1 = 0x04 also unmaps the IPL, so the SPC runs zeroed RAM (NOPs) from
    # $FFC0 and wraps through $FFFF.
    m = sdnes.Machine(make_rom())
    m.apu_spc_write(0xF1, 0x04)   # enable timer 2
    m.apu_spc_write(0xFC, 0x01)   # divide by 1
    m.idle(FRAME_CLOCKS)
    m.read(0x2140)                # a CPU port access catches the SPC up
    cycles = m.apu_spc_cycles()
    # Timers start at SPC cycle 0, so the ticks are cycles // 16; the output keeps four bits.
    assert m.apu_spc_read(0xFF) == (cycles // 16) & 0x0F
