"""Register model visible through the bindings. Width rules are unit-tested in Rust."""
import sdnes


def test_power_on_registers_match_hardware_reset():
    m = sdnes.Machine()
    s = m.cpu_state()
    assert s["e"] is True
    assert s["sp"] == 0x01FF
    assert s["p"] == 0x34  # I | M | X
    assert s["pb"] == 0
    assert s["db"] == 0


def test_reset_vector_sets_pc_without_costing_time():
    rom = bytearray(0x10000)
    rom[0x7FFC] = 0x34  # $00:FFFC is ROM index $7FFC in LoROM
    rom[0x7FFD] = 0x12
    m = sdnes.Machine(bytes(rom))
    s = m.cpu_state()
    assert s["pc"] == 0x1234
    assert s["clock"] == 0


def test_accumulator_halves_are_consistent():
    m = sdnes.Machine()
    s = m.cpu_state()
    assert s["c"] == (s["b"] << 8) | s["a"]