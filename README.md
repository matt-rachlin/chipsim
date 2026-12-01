# chipsim

Rust `no_std` drivers for two common embedded parts, each paired with a register-level simulator,
so the driver is tested on an ordinary computer with no hardware and the same driver code is meant
to run on a microcontroller.

| Crate | What it is |
|---|---|
| `enc28j60` | `no_std` driver for the Microchip ENC28J60 10Base-T Ethernet controller over SPI (`embedded-hal` 1.0 `SpiDevice`, `DelayNs`) |
| `enc28j60-sim` | `std` simulator of the ENC28J60 that implements `SpiDevice` |
| `ds3231` | `no_std` driver for the Maxim DS3231 temperature-compensated real-time clock over I2C (`embedded-hal` 1.0 `I2c`) |
| `ds3231-sim` | `std` simulator of the DS3231 that implements `I2c` |
| `chipsim-examples` | host programs that run each driver against its simulator |

Both drivers have an optional `defmt` feature. `unsafe` is forbidden in every crate.

## Why it exists

Driver bugs on small parts are usually a wrong register address, a wrong bit, a wrong bank, or a
flag cleared the wrong way, and they tend to show up only on the bench. Here each simulator is
written from the datasheet with its own register table, separate from the driver's constants. A
wrong address in either place makes a test fail instead of agreeing with itself. The simulators
are stricter than the chips: an operation the datasheet forbids or leaves undefined is refused
with an error the test can see. The tests also assert on the exact bytes on the bus, so a driver
that gets the right answer with the wrong traffic still fails.

## Features and datasheet sections

Sources: ENC28J60 datasheet, Microchip DS39662E; ENC28J60 silicon errata, Microchip DS80349C;
DS3231 datasheet, Maxim 19-5170 Rev 10 (3/15). The DS3231 datasheet does not number its sections,
so its rows cite headings, figures, tables and pages. No datasheet text is copied here.

### `enc28j60`

| Feature | Datasheet section |
|---|---|
| SPI commands RCR, RBM, WCR, WBM, BFS, BFC, SRC | DS39662E 4.2, Table 4-1 |
| Bank switching through ECON1.BSEL | 3.1, Tables 3-1 and 3-2 |
| MAC and MII reads with the dummy byte | 4.2.1, Figure 4-4 |
| Buffer memory read and write, pointer wrap | 3.2, 4.2.2, 4.2.4 |
| PHY registers through the MII interface | 3.3, 3.3.1, 3.3.2, Table 3-3 |
| Soft reset, then a 1 ms wait | 4.2.7, 11.2; errata issue 2 |
| Initialisation: buffers, filters, MAC, PHY | 6.0 to 6.6 |
| Receive buffer starting at `0000h` | 6.1; errata issue 5 |
| Send a frame and read the transmit status vector | 7.1, Table 7-1, 11.3; errata issues 12 and 13 |
| Transmit reset before every request; poll TXIF or TXERIF, then clear TXRTS | 11.3, 12.1.3, 12.1.4; errata issues 12 and 13, Example 1 |
| Late collision retried at most 16 times | errata issue 13, Example 1 |
| Receive a frame with the receive status vector | 7.2, Table 7-3 |
| Pending packets read from EPKTCNT, not PKTIF (PKTIF documented as unreliable) | 7.2.4; errata issue 6 |
| Corrupt receive header (odd or out-of-range next pointer) reported, not followed | 7.2.2 |
| ERXRDPT always odd | 7.2.4; errata issue 14, Example 2 |
| Link status (PHSTAT2.LSTAT) | Register 3-6 |
| Interrupt flags and enables, link change interrupt | 12.1.5, Registers 12-2 and 12-3 |
| Silicon revision (EREVID) | Table 3-2; errata Table 1 |

### `ds3231`

| Feature | Datasheet section (19-5170 Rev 10) |
|---|---|
| I2C address `1101000`, write and write-then-read transfers | "I2C Serial Data Bus", Figures 3 and 4 (p. 16), Figure 5 (p. 17) |
| Register pointer auto-increment and wrap from `12h` to `00h` | "Address Map", p. 11 |
| Time and date in BCD, century bit, day of week | Figure 1 (p. 11), "Clock and Calendar" (pp. 11 and 12) |
| 12-hour and 24-hour mode | "Clock and Calendar", p. 12 |
| Leap years, valid up to 2100 | Features, p. 1 |
| Alarm 1 and alarm 2 with every match mode | Figure 1, "Alarms" and Table 2, p. 12 |
| Control: EOSC, BBSQW, CONV, RS2 and RS1, INTCN, A2IE, A1IE | "Control Register (0Eh)", p. 13 |
| Square wave at 1 Hz, 1.024, 4.096 or 8.192 kHz | "Control Register (0Eh)", p. 13 |
| Status: OSF, EN32kHz (32 kHz output), BSY, A2F, A1F | "Status Register (0Fh)", p. 14 |
| Aging offset, two's complement | "Aging Offset (10h)", p. 14 |
| Temperature, 10-bit two's complement, 0.25 C resolution | "Temperature Registers (11h–12h)", p. 15 |

## Demo

Real output of the host examples, run on 2026-12-01 with rustc 1.99.1:

```console
$ cargo run -q -p chipsim-examples --bin enc28j60_send_reinject
enc28j60: init done in 49 SPI transactions
enc28j60: revision 0x06, link up true
enc28j60: sent 60 bytes, TSV done=true broadcast=true bytes_on_wire=64
enc28j60: simulator captured 60 bytes
enc28j60: harness re-injected the captured frame, EPKTCNT=1
enc28j60: received 60 bytes, received_ok=true broadcast=true
enc28j60: received frame equals sent frame: true

$ cargo run -q -p chipsim-examples --bin ds3231_clock
ds3231: power-on OSF=true time 2000-01-01 (day 1) 00:00:00
ds3231: I2C write to 0x68: [00, 50, 59, 71, 04, 30, 04, 31]
ds3231: alarm1 = DateHourMinuteSecond { date: 1, hour: 0, minute: 0, second: 5 }
ds3231: alarm2 = EveryMinute
ds3231: 2031-05-01 (day 5) 00:00:00 A1F=false A2F=true INT asserted=true
ds3231: 2031-05-01 (day 5) 00:00:05 A1F=true A2F=false INT asserted=true
ds3231: after 16 s: 2031-05-01 (day 5) 00:00:06 in H12
ds3231: temperature 23.75 C (95 quarter degrees)
ds3231: aging offset -3, square wave 1 Hz, 32 kHz output true
ds3231: 56 I2C transactions recorded, 0 refused
```

The ENC28J60 example does not loop the frame back through the chip: the program, acting as the
test harness, injects the frame the simulator captured into the simulator's receive FIFO. The
last line is the program's own comparison of the bytes sent and received.

The DS3231 example sets a fictional 30 April 2031 at 23:59:50 in 12-hour mode (the hours byte
`71` is 12-hour mode, PM, 11) and lets the simulated clock run across midnight and the month end.

The test suite, same run (lines with zero tests left out):

```console
$ cargo test --workspace --locked
     Running tests/start_rtc.rs (target/debug/deps/start_rtc-bb2c491abf5bdef5)
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/driver.rs (target/debug/deps/driver-e9ed4f4a99e44183)
test result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.29s
     Running unittests src/lib.rs (target/debug/deps/ds3231_sim-79c34587d3633f3f)
test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.04s
     Running tests/driver.rs (target/debug/deps/driver-53a7f6c0b86ba089)
test result: ok. 32 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.34s
     Running unittests src/lib.rs (target/debug/deps/enc28j60_sim-052ac98b4b811089)
test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s
   Doc-tests ds3231
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
   Doc-tests enc28j60
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

In order: the `start_rtc` snippet tests, `ds3231` driver tests, `ds3231-sim` self-tests,
`enc28j60` driver tests, `enc28j60-sim` self-tests and the two crate doc examples. That is 111
tests in total (3 + 34 + 16 + 32 + 24 + 1 + 1).

## On a real microcontroller

**Untested on hardware.** The functions below are in `examples/src/lib.rs`, so the compiler
checks them against the `embedded-hal` 1.0 traits, and CI builds both drivers for
`thumbv7em-none-eabihf` (Cortex-M4F) and `thumbv6m-none-eabi` (Cortex-M0). Nobody has run them
on a board. Pass in the `I2c`,
`SpiDevice` and `DelayNs` implementations from your HAL.

```rust
use ds3231::{Alarm1, DateTime, Ds3231, HourMode};
use embedded_hal::i2c::I2c;

/// Set the clock if it lost time, then arm a daily 07:00:00 alarm on INT/SQW. The alarm is
/// written in the hour mode the chip is in, and a stale A1F is cleared before the interrupt is
/// enabled, so INT asserts only when the alarm is due. Untested on hardware.
pub fn start_rtc<I: I2c>(i2c: I, now: &DateTime) -> Result<Ds3231<I>, ds3231::Error<I::Error>> {
    let mut rtc = Ds3231::new(i2c);
    if rtc.has_been_stopped()? {
        rtc.set_datetime(now, HourMode::H24)?;
        rtc.clear_has_been_stopped_flag()?;
    }
    let daily = Alarm1::HourMinuteSecond { hour: 7, minute: 0, second: 0 };
    let mode = rtc.hour_mode()?;
    rtc.set_alarm1(&daily, mode)?;
    rtc.clear_alarm1_flag()?;
    rtc.enable_alarm_interrupts(true, false)?;
    Ok(rtc)
}
```

`start_ethernet` in the same file does the same for the ENC28J60: `init`, then `send`. The
`start_rtc` function is tested against the simulator in `examples/tests/start_rtc.rs`, including
a running clock with a stale A1F, in both hour modes.

## Testing

What was tested, all on the host against the simulators in this repository:

- Every driver function runs against its simulator. Tests check the result and, where the bus
  traffic is the point, the exact SPI or I2C bytes (`crates/*/tests/driver.rs`).
- Each simulator has self-tests that drive it with raw bus bytes and do not use the driver
  (`crates/*-sim/src/tests.rs`).
- Property tests (proptest) cover BCD conversion, 12/24-hour encoding and mode switches, time
  rollovers against a Gregorian reference (random instants from 2000 to 2099, and instants near
  every month end), set/get round trips of the time, both alarms, the temperature and the aging
  offset (`ds3231`), and random-length packet round trips (`enc28j60`).
- An exhaustive test rolls the last second of every month from 2000 to 2099 (`ds3231-sim`).
- Three ENC28J60 silicon errata are modelled as faults a test can switch on
  (`enc28j60_sim::Errata`): issue 12 (the transmit logic stalls after an abort until TXRST),
  issue 13 (an abort leaves TXRTS set and TXIF clear) and issue 14 (an even ERXRDPT corrupts the
  next packet header). The errata give the symptom, not the mechanism; how the simulator produces
  each one is its own choice, stated on each field. A driver without the work around fails a
  behaviour test, not only a byte-trace test.
- Deliberate breaks were tried by hand and reverted, never committed. Each one below made at least
  one test fail:

| Break | Caught by |
|---|---|
| DS3231 I2C address `69h` instead of `68h` | `aging_offset_round_trip_bytes`, `alarm1_fires_and_drives_int` and others |
| PM bit at bit 4 instead of bit 5 | `set_datetime_bytes_12h`, `alarm_hour_in_12h_mode` and others |
| Alarm 2 base address `0Ch` instead of `0Bh` | `alarm2_bytes_for_every_row_of_table_2` and others |
| RS1 and RS2 swapped | `square_wave_and_32khz_control` |
| Clearing a status flag writes A1F and A2F back as read, not as 1 | `power_on_time_and_osf`, `alarm1_fires_and_drives_int`, `square_wave_and_32khz_control` |
| Status writes always write OSF as 1 instead of as read | `alarm_flag_clear_writes_osf_as_read_and_never_clears_it`, `square_wave_and_32khz_control` |
| Conversion start checks BSY only, not CONV | `conversion_refused_while_conv_set_before_bsy`, `temperature_conversion_and_quarter_degrees` |
| `start_rtc` without clearing A1F before enabling the interrupt | `start_rtc_does_not_fire_on_a_stale_alarm_flag` |
| `start_rtc` arms the alarm in 24-hour mode whatever the chip's mode | `start_rtc_arms_the_alarm_in_the_chip_hour_mode` |
| ENC28J60 `send` without the TXRST pulse | `send_after_abort_survives_stalled_transmit_logic`, `hung_transmit_times_out_then_recovers` and two others |
| ENC28J60 `send` does not clear TXRTS after the poll | `abort_with_stuck_txrts_is_reported_and_recovered`, `late_collision_retries_are_bounded` and one other |
| ENC28J60 `send` without the late collision retry | `late_collision_is_retried`, `late_collision_retries_are_bounded` |
| ENC28J60 ERXRDPT written as the even next pointer | `receive_survives_even_erxrdpt_corruption_fault`, `receive_one_packet_and_free_it` |
| ENC28J60 receive header check replaced by `if false` | `corrupt_receive_header_is_reported` |
| Temperature fraction taken from the wrong bits | `datasheet_temperature_example` and two others |
| Control read-modify-write writes CONV back | `temperature_conversion_and_quarter_degrees` |
| No leap years in the driver's date check | `leap_day_rollovers`, `rollovers_near_month_ends` |
| Weekday alarm without the DY/DT bit | `alarm1_bytes_for_every_row_of_table_2` and others |
| 12 AM encoded as hour 0 | `hour_round_trip` and others |
| Simulator: February always 28 days | `every_month_end_of_the_century_rolls_over`, `illegal_writes_are_refused` |
| Simulator: pointer wraps at `11h` | `pointer_auto_increments_and_wraps_after_12h` |
| Simulator: century bit never toggles | `twelve_hour_rollovers` |
| Simulator: alarm 2 ignores the 00 seconds rule | `alarm_flags_and_interrupt_pin` |
| Simulator: OSF can be set by writing 1 | `status_flags_clear_only` |

One of these first slipped through. The random calendar property test missed "February always 28
days" in the simulator, which is why the exhaustive month-end test exists.

What was not tested:

- No hardware. Neither driver has run on a real ENC28J60 or DS3231, and neither simulator has
  been compared with a real chip. A simulator and a driver written from the same reading of a
  datasheet can share a misreading.
- No timing: SPI and I2C clock rates, bus errors, clock stretching, conversion and reset timing.
- The `thumbv7em-none-eabihf` builds prove the drivers compile for a Cortex-M4F, nothing more.

## Limitations

- `ds3231` sets years 2000 to 2099 only. It reads 2100 to 2199 if the century bit is set, but the
  chip's leap-year compensation is valid only up to 2100.
- `ds3231` does not block waiting for a temperature conversion. Start one, then poll
  `temperature_conversion_pending`.
- `Ds3231::set_hour_mode` reads and then writes the hours register in two transactions. A rollover
  between them is lost.
- The DS3231 simulator does not model the automatic conversion's BSY window, the power-on
  conversion, the aging offset's effect on frequency, the reset pin, or the INT/SQW pin on battery
  (except BBSQW for the square wave). Where it had to read the datasheet beyond what it states,
  the code says `UNVERIFIED against datasheet`. That covers pointers above `12h`, the leap-year
  rule, alarm and clock hours in different modes, the user buffer on a repeated START, a 0
  written to CONV during a conversion, and a 1 written to OSF. The simulator treats OSF as
  clear-only, like A1F and A2F: writing 0 clears it and writing 1 leaves it unchanged. Page 14
  says the second half for A1F and A2F only; for OSF it says just that the bit stays 1 until
  written 0. The driver therefore writes OSF back as read and never writes it 1 unless it read
  1.
- The ENC28J60 simulator does not model DMA, self-test, MII scan, power save, the receive filters
  other than the CRC check, or timing. Collisions and the three errata faults happen only when a
  test asks for them.
- `Enc28j60::send` takes no delay, so its wait for the transmit to finish is bounded by a count
  of register reads (`TX_POLL_LIMIT`, 100 000 reads of EIR), not by time. How long that is
  depends on the SPI clock. The reset and PHY waits delay between polls and are bounded in time.
- No `async` API.

## Building

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo +1.85 test --workspace --locked
cargo build -p ds3231 --no-default-features --target thumbv7em-none-eabihf
cargo build -p enc28j60 --no-default-features --features defmt --target thumbv6m-none-eabi
```

`rust-toolchain.toml` selects stable with rustfmt, clippy and the Cortex-M4F target. CI pins
1.99.1 for every job except the MSRV one, so a newer stable release with new lints does not fail
the build; it is raised by hand.

Status: every command above, and every step in `.github/workflows/ci.yml` (all eight no_std
builds, both examples and the MSRV build and test on 1.85), passed locally on 2026-12-01 with
rustc 1.99.1 and 1.85.1. The workflow itself has not run on this branch. Simulator-tested only,
never on hardware. See [docs/DESIGN.md](docs/DESIGN.md) for the original design record and
[AGENTS.md](AGENTS.md) for the working rules.

---
generated_by: Claude Opus 5.5 (claude-opus-5-5)
