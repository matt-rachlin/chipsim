//! Simulator self-tests over raw I2C bytes, independent of the driver crate.

use super::*;
use proptest::prelude::*;

fn write(sim: &mut Ds3231Sim, bytes: &[u8]) -> Result<(), SimError> {
    sim.write(ADDRESS, bytes)
}

fn read_from(sim: &mut Ds3231Sim, reg: u8, n: usize) -> Vec<u8> {
    let mut buf = vec![0; n];
    sim.write_read(ADDRESS, &[reg], &mut buf).unwrap();
    buf
}

#[test]
fn power_on_state() {
    let mut sim = Ds3231Sim::new();
    let all = read_from(&mut sim, 0x00, 19);
    // 01/01/00, day 1, 00:00:00; control 1Ch; status OSF and EN32kHz.
    assert_eq!(&all[..7], &[0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00]);
    assert_eq!(all[0x0E], 0x1C);
    assert_eq!(all[0x0F], 0x88);
    assert_eq!(&all[0x10..], &[0, 0, 0]);
}

#[test]
fn pointer_auto_increments_and_wraps_after_12h() {
    let mut sim = Ds3231Sim::new();
    write(&mut sim, &[0x10, 0x05]).unwrap();
    // Read 4 bytes from 11h: 11h, 12h, then wrap to 00h and 01h.
    let got = read_from(&mut sim, 0x11, 4);
    assert_eq!(got, vec![0x00, 0x00, 0x00, 0x00]);
    assert_eq!(sim.pointer(), 0x02);
    // A read without a pointer write continues from the stored pointer (Figure 4).
    let mut one = [0u8; 1];
    sim.read(ADDRESS, &mut one).unwrap();
    assert_eq!(one, [0x00]); // hours
    assert_eq!(sim.pointer(), 0x03);
}

#[test]
fn write_into_temperature_is_refused_and_changes_nothing() {
    let mut sim = Ds3231Sim::new();
    // 10h aging, then 11h temperature: refused, nothing changes.
    assert_eq!(
        write(&mut sim, &[0x10, 0x7F, 0x01]),
        Err(SimError::ReadOnlyRegister { name: "TEMP_MSB" })
    );
    assert_eq!(sim.register(0x10), 0x00);
    assert_eq!(sim.errors().len(), 1);
    // The refused transaction is still recorded.
    assert_eq!(
        sim.transactions()[0].ops,
        vec![Op::Write(vec![0x10, 0x7F, 0x01])]
    );
}

#[test]
fn wrong_address_is_not_acknowledged() {
    let mut sim = Ds3231Sim::new();
    let e = sim.write(0x57, &[0x00]).unwrap_err();
    assert_eq!(e, SimError::Nack { address: 0x57 });
    assert_eq!(
        embedded_hal::i2c::Error::kind(&e),
        ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address)
    );
}

#[test]
fn illegal_writes_are_refused() {
    let mut sim = Ds3231Sim::new();
    assert_eq!(write(&mut sim, &[0x13]), Err(SimError::BadPointer(0x13)));
    assert_eq!(
        write(&mut sim, &[0x00, 0x80]),
        Err(SimError::ReadOnlyBits {
            name: "SECONDS",
            bits: 0x80
        })
    );
    assert_eq!(
        write(&mut sim, &[0x00, 0x5A]),
        Err(SimError::IllegalValue {
            name: "SECONDS",
            value: 0x5A
        })
    );
    assert_eq!(
        write(&mut sim, &[0x00, 0x60]),
        Err(SimError::IllegalValue {
            name: "SECONDS",
            value: 0x60
        })
    );
    assert_eq!(
        write(&mut sim, &[0x02, 0x24]),
        Err(SimError::IllegalValue {
            name: "HOURS",
            value: 0x24
        })
    );
    // 12-hour mode, hour 0 does not exist.
    assert_eq!(
        write(&mut sim, &[0x02, 0x40]),
        Err(SimError::IllegalValue {
            name: "HOURS",
            value: 0x40
        })
    );
    // 30 February 2023.
    assert_eq!(
        write(&mut sim, &[0x04, 0x30, 0x02, 0x23]),
        Err(SimError::IllegalDate {
            date: 30,
            month: 2,
            year: 23
        })
    );
    // 29 February 2024 is fine.
    write(&mut sim, &[0x04, 0x29, 0x02, 0x24]).unwrap();
    // BSY is read-only; status bits 6..4 are fixed zero.
    assert_eq!(
        write(&mut sim, &[0x0F, 0x0C]),
        Err(SimError::ReadOnlyBits {
            name: "STATUS",
            bits: 0x04
        })
    );
    // Alarm 1 masks A1M4..A1M1 = 0101 is not in Table 2.
    assert_eq!(
        write(&mut sim, &[0x07, 0x80, 0x00, 0x80, 0x01]),
        Err(SimError::IllegalAlarmMask {
            alarm: Alarm::One,
            masks: 0b0101
        })
    );
    // Alarm 2 masks A2M4..A2M2 = 010.
    assert_eq!(
        write(&mut sim, &[0x0B, 0x00, 0x80, 0x01]),
        Err(SimError::IllegalAlarmMask {
            alarm: Alarm::Two,
            masks: 0b010
        })
    );
    assert_eq!(sim.errors().len(), 10);
}

#[test]
fn status_flags_clear_only() {
    let mut sim = Ds3231Sim::new();
    // Writing 1 to OSF leaves it set (the simulator's assumption, UNVERIFIED against
    // datasheet); writing 0 clears it. EN32kHz is ordinary read/write.
    write(&mut sim, &[0x0F, 0x80]).unwrap();
    assert_eq!(sim.register(0x0F), 0x80);
    write(&mut sim, &[0x0F, 0x08]).unwrap();
    assert_eq!(sim.register(0x0F), 0x08);
    // Writing 1 to A1F when it is 0 does not set it.
    write(&mut sim, &[0x0F, 0x0B]).unwrap();
    assert_eq!(sim.register(0x0F), 0x08);
}

#[test]
fn user_buffer_freezes_time_during_a_read() {
    let mut sim = Ds3231Sim::new();
    write(&mut sim, &[0x00, 0x59]).unwrap();
    let before = read_from(&mut sim, 0x00, 1);
    sim.advance_secs(1);
    let after = read_from(&mut sim, 0x00, 2);
    assert_eq!(before, vec![0x59]);
    assert_eq!(after, vec![0x00, 0x01]);
}

#[test]
fn seconds_write_resets_the_countdown() {
    let mut sim = Ds3231Sim::new();
    sim.advance_ms(900);
    write(&mut sim, &[0x00, 0x10]).unwrap();
    sim.advance_ms(900);
    assert_eq!(sim.register(0x00), 0x10);
    sim.advance_ms(100);
    assert_eq!(sim.register(0x00), 0x11);
}

#[test]
fn twelve_hour_rollovers() {
    let mut sim = Ds3231Sim::new();
    // 11:59:59 PM, 31 Dec 99, day 7, century 0.
    write(
        &mut sim,
        &[0x00, 0x59, 0x59, 0x40 | 0x20 | 0x11, 0x07, 0x31, 0x12, 0x99],
    )
    .unwrap();
    sim.advance_secs(1);
    let r = read_from(&mut sim, 0x00, 7);
    // 12:00:00 AM, 1 Jan 00, day 1, century bit set.
    assert_eq!(r, vec![0x00, 0x00, 0x52, 0x01, 0x01, 0x81, 0x00]);
    // 11:59:59 AM to 12:00:00 PM.
    write(&mut sim, &[0x00, 0x59, 0x59, 0x51]).unwrap();
    sim.advance_secs(1);
    assert_eq!(sim.register(0x02), 0x72);
    // 12:59:59 PM to 1:00:00 PM.
    write(&mut sim, &[0x00, 0x59, 0x59, 0x72]).unwrap();
    sim.advance_secs(1);
    assert_eq!(sim.register(0x02), 0x61);
}

#[test]
fn alarm_flags_and_interrupt_pin() {
    let mut sim = Ds3231Sim::new();
    // Alarm 1 when seconds = 05 (A1M4..A1M2 set); alarm 2 once per minute.
    write(&mut sim, &[0x07, 0x05, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80]).unwrap();
    // INTCN with A1IE only.
    write(&mut sim, &[0x0E, 0x05]).unwrap();
    sim.advance_secs(4);
    assert_eq!(sim.register(0x0F) & 0x03, 0);
    assert!(!sim.interrupt_asserted());
    sim.advance_secs(1);
    assert_eq!(sim.register(0x0F) & 0x03, 0x01);
    assert!(sim.interrupt_asserted());
    sim.advance_secs(55);
    assert_eq!(sim.register(0x0F) & 0x03, 0x03);
}

#[test]
fn square_wave_and_32khz() {
    let mut sim = Ds3231Sim::new();
    assert_eq!(sim.square_wave_hz(), None);
    assert!(sim.output_32khz());
    write(&mut sim, &[0x0E, 0x08]).unwrap();
    assert_eq!(sim.square_wave_hz(), Some(1024));
    sim.set_battery_powered(true);
    assert_eq!(sim.square_wave_hz(), None);
    write(&mut sim, &[0x0E, 0x48]).unwrap();
    assert_eq!(sim.square_wave_hz(), Some(1024));
}

#[test]
fn oscillator_stop_sets_osf_and_halts_time() {
    let mut sim = Ds3231Sim::new();
    write(&mut sim, &[0x0F, 0x08]).unwrap();
    sim.stop_oscillator();
    sim.advance_secs(5);
    assert_eq!(sim.register(0x00), 0x00);
    assert_eq!(sim.register(0x0F) & 0x80, 0x80);
    sim.start_oscillator();
    sim.advance_secs(5);
    assert_eq!(sim.register(0x00), 0x05);
    // EOSC on battery stops the oscillator and sets OSF.
    write(&mut sim, &[0x0F, 0x08]).unwrap();
    write(&mut sim, &[0x0E, 0x9C]).unwrap();
    assert!(sim.oscillator_running());
    sim.set_battery_powered(true);
    assert!(!sim.oscillator_running());
    assert_eq!(sim.register(0x0F) & 0x80, 0x80);
}

#[test]
fn temperature_conversion() {
    let mut sim = Ds3231Sim::new();
    sim.set_ambient_quarters(101); // +25.25 C, the datasheet example 0001 1001 01b
    write(&mut sim, &[0x0E, 0x3C]).unwrap();
    assert_eq!(sim.register(0x0F) & 0x04, 0x04);
    assert_eq!(
        write(&mut sim, &[0x0E, 0x3C]),
        Err(SimError::ConversionBusy)
    );
    sim.advance_ms(u64::from(DEFAULT_CONVERSION_MS));
    assert_eq!(sim.register(0x0E), 0x1C);
    assert_eq!(sim.register(0x0F) & 0x04, 0);
    assert_eq!(read_from(&mut sim, 0x11, 2), vec![0x19, 0x40]);
    // Automatic conversion every 64 s.
    sim.set_ambient_quarters(-1);
    sim.advance_secs(64);
    assert_eq!(read_from(&mut sim, 0x11, 2), vec![0xFF, 0xC0]);
}

#[test]
fn every_month_end_of_the_century_rolls_over() {
    // Last second of every month from 2000 to 2099, against the Gregorian reference below.
    let mut sim = Ds3231Sim::new();
    for year in 2000..2100i64 {
        for month in 1..=12i64 {
            let next = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            let last = days_from_civil(next.0, next.1, 1) - 1;
            let (_, _, d) = civil_from_days(last);
            write(
                &mut sim,
                &[
                    0x00,
                    0x59,
                    0x59,
                    0x23,
                    0x01,
                    to_bcd(d as u8),
                    to_bcd(month as u8),
                    to_bcd((year - 2000) as u8),
                ],
            )
            .unwrap();
            sim.advance_secs(1);
            let r = read_from(&mut sim, 0x04, 3);
            let century = if next.0 == 2100 { 0x80 } else { 0x00 };
            assert_eq!(
                r,
                vec![
                    0x01,
                    century | to_bcd(next.1 as u8),
                    to_bcd((next.0 % 100) as u8)
                ],
                "{year}-{month}-{d}"
            );
        }
    }
}

// ---- calendar against an independent reference ----

/// Days since 2000-01-01 for a proleptic Gregorian date (H. Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 - 10_957
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468 + 10_957;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if m <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        m,
        d,
    )
}

proptest! {
    #[test]
    fn calendar_matches_gregorian_2000_to_2099(
        start in 0i64..(days_from_civil(2099, 12, 31) * 86_400),
        step in 0u64..100_000,
        h12 in any::<bool>(),
    ) {
        let (y, m, d) = civil_from_days(start.div_euclid(86_400));
        let s = start.rem_euclid(86_400);
        let (hh, mm, ss) = (s / 3600, s / 60 % 60, s % 60);
        let mut sim = Ds3231Sim::new();
        let dow = (start.div_euclid(86_400) + 5).rem_euclid(7) + 1; // 2000-01-01 was a Saturday
        write(&mut sim, &[
            0x00, to_bcd(ss as u8), to_bcd(mm as u8), encode_hour(hh as u8, h12),
            dow as u8, to_bcd(d as u8), to_bcd(m as u8), to_bcd((y - 2000) as u8),
        ]).unwrap();
        sim.advance_secs(step);
        let end = start + step as i64;
        let (ey, em, ed) = civil_from_days(end.div_euclid(86_400));
        let es = end.rem_euclid(86_400);
        let r = read_from(&mut sim, 0x00, 7);
        prop_assert_eq!(bcd(r[0]) as i64, es % 60);
        prop_assert_eq!(bcd(r[1]) as i64, es / 60 % 60);
        prop_assert_eq!(decode_hour(r[2]), ((es / 3600) as u8, h12));
        prop_assert_eq!(r[3] as i64, (end.div_euclid(86_400) + 5).rem_euclid(7) + 1);
        prop_assert_eq!(bcd(r[4]) as i64, ed);
        prop_assert_eq!(bcd(r[5] & 0x1F) as i64, em);
        prop_assert_eq!(bcd(r[6]) as i64 + 2000 + if r[5] & 0x80 != 0 { 100 } else { 0 }, ey);
    }

    #[test]
    fn hour_encoding_round_trips(h in 0u8..24, h12 in any::<bool>()) {
        prop_assert_eq!(decode_hour(encode_hour(h, h12)), (h, h12));
    }
}
