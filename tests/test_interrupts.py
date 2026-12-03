"""Interrupt entry through the Python bindings.

NMI and IRQ are scheduled as events. The core latches them and takes them
at the next instruction boundary. The vectors below are emulation-mode
entries in this test ROM.
"""

from sdnes import Machine

ROM_SIZE = 0x8000  # 32 KB LoROM: bank $00 $8000-$FFFF is ROM offsets 0-$7FFF
NOP = 0xEA
CLI = 0x58

ENTRY = 0x8000       # reset target
EMU_NMI = 0x9500     # emulation NMI vector target ($FFFA)
EMU_IRQ_BRK = 0x9300  # emulation IRQ/BRK vector target ($FFFE)


def make_rom(code: bytes) -> bytes:
    rom = bytearray([NOP]) * ROM_SIZE
    rom[0 : len(code)] = code

    def put16(offset: int, value: int) -> None:
        rom[offset] = value & 0xFF
        rom[offset + 1] = (value >> 8) & 0xFF

    put16(0x7FFC, ENTRY)         # RESET ($FFFC)
    put16(0x7FFA, EMU_NMI)       # NMI, emulation ($FFFA)
    put16(0x7FFE, EMU_IRQ_BRK)   # IRQ/BRK, emulation ($FFFE)
    return bytes(rom)


def test_scheduled_nmi_is_taken_even_though_i_is_set():
    # After reset, I is set. NMI is not maskable, so it still vectors.
    m = Machine(make_rom(bytes([NOP, NOP])))
    m.schedule(0, "nmi")
    m.step()  # NOP runs; the NMI event fires during its fetch and latches
    assert m.cpu_state()["pc"] == ENTRY + 1
    m.step()  # NMI is taken at the instruction boundary
    state = m.cpu_state()
    assert state["pc"] == EMU_NMI
    assert state["pb"] == 0


def test_scheduled_irq_is_held_while_masked_then_taken_after_cli():
    # Program: NOP, CLI, NOP. The IRQ latches during the first NOP.
    m = Machine(make_rom(bytes([NOP, CLI, NOP])))
    m.schedule(0, "irq")
    m.step()  # NOP: IRQ latches, I is still set
    assert m.cpu_state()["pc"] == ENTRY + 1
    m.step()  # I is still set, so IRQ is held; CLI clears I
    assert m.cpu_state()["pc"] == ENTRY + 2
    m.step()  # I is clear, so the latched IRQ is taken now
    assert m.cpu_state()["pc"] == EMU_IRQ_BRK