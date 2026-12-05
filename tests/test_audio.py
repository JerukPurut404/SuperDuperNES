"""Audio output: planar bytes from get_audio(), draining, and save states.

The DSP makes one stereo frame per 32 SPC700 cycles. Frames wait in a queue
until the frontend drains them with get_audio(). The queue is not part of a
save state. Each test calls start_video() so the scanline events drive the
APU catch-up.
"""
import numpy as np
import sdnes

ROM_SIZE = 0x8000
LINE_CLOCKS = 1364
FRAME_CLOCKS = 262 * LINE_CLOCKS
DSP_ADDR = 0xF2
DSP_DATA = 0xF3


def make_rom():
    """32 KB LoROM. The reset vector points at a JMP that spins at $8000."""
    rom = bytearray(ROM_SIZE)
    rom[0:3] = bytes([0x4C, 0x00, 0x80])          # JMP $8000
    rom[0x7FD5] = 0x20                            # map mode: LoROM, slow
    rom[0x7FD7] = 0x05                            # ROM size code: 32 KB
    rom[0x7FDC:0x7FDE] = bytes([0x00, 0x00])      # checksum complement
    rom[0x7FDE:0x7FE0] = bytes([0xFF, 0xFF])      # checksum
    rom[0x7FFC:0x7FFE] = bytes([0x00, 0x80])      # reset vector -> $8000
    return bytes(rom)


def dsp_write(m, reg, value):
    m.apu_spc_write(DSP_ADDR, reg)
    m.apu_spc_write(DSP_DATA, value)


def start_tone(m):
    """Keys voice 0 on a looping BRR block at $0300 (shift 11, filter 0,
    loop and end set), so the output is a steady tone."""
    # Sample directory at $0200: entry 0 has start $0300 and loop $0300.
    for offset, byte in enumerate([0x00, 0x03, 0x00, 0x03]):
        m.apu_spc_write(0x0200 + offset, byte)
    m.apu_spc_write(0x0300, 0xB3)                 # header: shift 11, loop, end
    for offset in range(1, 9):
        m.apu_spc_write(0x0300 + offset, 0x77)
    dsp_write(m, 0x6C, 0x00)                      # FLG: out of reset, unmuted
    dsp_write(m, 0x5D, 0x02)                      # DIR: table at $0200
    dsp_write(m, 0x0C, 0x7F)                      # MVOLL
    dsp_write(m, 0x1C, 0x7F)                      # MVOLR
    dsp_write(m, 0x00, 0x7F)                      # V0 VOLL
    dsp_write(m, 0x01, 0x7F)                      # V0 VOLR
    dsp_write(m, 0x02, 0x00)                      # V0 PITCHL
    dsp_write(m, 0x03, 0x10)                      # V0 PITCHH: $1000 = 32 kHz
    dsp_write(m, 0x04, 0x00)                      # V0 SRCN
    dsp_write(m, 0x05, 0x00)                      # V0 ADSR1: off, so GAIN applies
    dsp_write(m, 0x07, 0x7F)                      # V0 GAIN: direct level
    dsp_write(m, 0x4C, 0x01)                      # KON voice 0


def run_frame(m):
    m.start_video()
    m.run_until(FRAME_CLOCKS)


def planar(audio):
    """Row 0 is the left channel, row 1 the right, as int16."""
    return np.frombuffer(audio, dtype="<i2").reshape(2, -1)


def test_silent_power_on_queues_frames_of_zeros():
    m = sdnes.Machine(make_rom())
    run_frame(m)
    audio = m.get_audio()
    assert isinstance(audio, bytes)
    assert len(audio) > 0 and len(audio) % 4 == 0
    assert not planar(audio).any()


def test_get_audio_drains_the_queue():
    m = sdnes.Machine(make_rom())
    run_frame(m)
    assert len(m.get_audio()) > 0
    assert m.get_audio() == b""


def test_keyed_tone_reaches_the_planar_output():
    m = sdnes.Machine(make_rom())
    start_tone(m)
    run_frame(m)
    frames = planar(m.get_audio())
    assert np.any(frames[0] != 0), "left channel is silent"
    assert np.any(frames[1] != 0), "right channel is silent"


def test_undrained_audio_is_not_carried_by_a_save_state():
    m = sdnes.Machine(make_rom())
    start_tone(m)
    run_frame(m)
    state = m.save_state()
    m.load_state(state)
    assert m.get_audio() == b""
