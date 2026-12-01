---
generated_by: Claude Sonnet 5.5 (claude-sonnet-5-5)
edited_by: Claude Opus 5.5 (claude-opus-5-5)
---
# chipsim: design

**This is the original design record**, kept for history. Where it and the
[README](../README.md) differ, the README describes what was built and tested. It was edited on
2026-12-01 only to remove claims the code does not meet.

Rust drivers for two common embedded parts, each paired with a register-level simulator, so the
driver is tested on the host with no hardware and the same driver code is meant to run on a
microcontroller. Neither driver has run on hardware.

Parts:
- Microchip ENC28J60 10Base-T Ethernet controller over SPI
- Maxim DS3231 temperature-compensated real-time clock over I2C

The simulator is written from the public datasheets and states the datasheet section each behaviour
implements. Datasheet text is not copied into the repo; cite section numbers.

## Stack
Rust stable, edition 2024, `no_std` drivers on `embedded-hal` 1.0 (`SpiDevice`, `I2c`, `DelayNs`), optional `defmt`, simulators in `std`.
Workspace crates:
- `enc28j60` (no_std driver: bank switching, register read/write, buffer memory, PHY, init sequence, send packet, receive packet with the receive status vector, link status, interrupt flags)
- `enc28j60-sim` (std: implements `SpiDevice` over an in-memory model of the registers, banks, 8 KiB buffer and the SPI opcodes RCR, RBM, WCR, WBM, BFS, BFC, SRC)
- `ds3231` (no_std driver: time and date in BCD, 12/24 hour, alarms 1 and 2, control and status, temperature read, aging offset)
- `ds3231-sim` (std: implements `I2c` over a register model with an adjustable clock that can tick)
- `examples/` (host examples that run the driver against the simulators; the Cortex-M builds are of the driver crates, done in CI, not of the examples)

## Quality bar
- driver crates build with `--no-default-features` for `thumbv7em-none-eabihf` and `thumbv6m-none-eabi` in CI; that proves they compile, nothing more
- tests drive each driver through the simulator and also assert on the recorded bus transactions (the exact SPI and I2C bytes), so a wrong opcode or bank is caught
- property tests (proptest) for BCD conversion, time rollovers (leap years, month ends), and packet round trips of random length
- the simulator rejects illegal operations (write to a read-only register, wrong bank) with an error the tests can see
- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, `cargo doc` clean in CI
- README with a demo transcript from a real run and a table mapping each driver feature to its datasheet section
- no hardware claims: say what was tested on the simulator only
