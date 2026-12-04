"""APU tests: port latches, ARAM, DSP ports, the SPC clock, and SPC700 halts.

Until A3 maps the boot routine, the SPC700 runs code placed in ARAM from $0000.
These tests drive the SPC side through apu_spc_read and apu_spc_write.
"""

import sdnes

ROM_SIZE = 0x8000
LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS
SPC_NUMERATOR = 5632          # ASSUMPTION: from memory, see RUST-NOTES.md
MASTER_DENOMINATOR = 118_125  # ASSUMPTION: from memory, see RUST-NOTES.md
MAX_INSTRUCTION_CYCLES = 12   # DIV, the longest opcode in the reference tables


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


def test_sleep_halts_the_spc_and_survives_a_save():
    # Program at $0000: SLEEP, then MOV A,#$55 and MOV $F4,A. If the SPC ran
    # the MOVs, the CPU would read $55 on port $2140. Halted, it reads zero.
    m = sdnes.Machine(make_rom())
    m.apu_spc_write(0x0000, 0xEF)   # SLEEP
    m.apu_spc_write(0x0001, 0xE8)   # MOV A,#$55
    m.apu_spc_write(0x0002, 0x55)
    m.apu_spc_write(0x0003, 0xC4)   # MOV $F4,A
    m.apu_spc_write(0x0004, 0xF4)
    m.idle(1000)                    # 47 SPC cycles owed
    m.read(0x2140)                  # a CPU port access catches the SPC up
    assert m.apu_spc_fault() is None, "SLEEP is a halt, not a fault"
    assert m.read(0x2140) == 0
    restored = sdnes.Machine(make_rom())
    restored.load_state(m.save_state())
    restored.idle(5000)
    restored.read(0x2140)
    assert restored.apu_spc_fault() is None
    assert restored.read(0x2140) == 0, "the halt must survive a save and load"


def test_timer_two_ticks_every_sixteen_spc_cycles():
    m = sdnes.Machine(make_rom())
    m.apu_spc_write(0xF1, 0x04)   # enable timer 2
    m.apu_spc_write(0xFC, 0x01)   # divide by 1
    m.idle(FRAME_CLOCKS)
    m.read(0x2140)                # a CPU port access catches the SPC up
    cycles = m.apu_spc_cycles()
    # Timers start at SPC cycle 0, so the ticks are cycles // 16; the output keeps four bits.
    assert m.apu_spc_read(0xFF) == (cycles // 16) & 0x0F
