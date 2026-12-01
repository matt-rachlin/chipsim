//! Driver tests against the simulator. Each test checks the driver's result and, where the bus
//! traffic is the point, the exact I2C bytes the simulator recorded.
//!
//! These tests run only against `ds3231-sim`; no hardware was involved. Dates are fictional.

use ds3231::{
    Alarm1, Alarm2, DateTime, Ds3231, Error, Field, HourMode, SquareWave, Temperature, bcd,
    decode_hour, encode_hour, regs,
};
use ds3231_sim::{Ds3231Sim, Op, SimError, Transaction};
use proptest::prelude::*;

fn rtc() -> Ds3231<Ds3231Sim> {
    Ds3231::new(Ds3231Sim::new())
}

fn take(rtc: &mut Ds3231<Ds3231Sim>) -> Vec<Transaction> {
    rtc.i2c_mut().take_transactions()
}

fn w(bytes: &[u8]) -> Transaction {
    Transaction {
        address: 0x68,
        ops: vec![Op::Write(bytes.to_vec())],
    }
}

fn wr(reg: u8, read: &[u8]) -> Transaction {
    Transaction {
        address: 0x68,
        ops: vec![Op::Write(vec![reg]), Op::Read(read.to_vec())],
    }
}

const T: DateTime = DateTime {
    year: 2031,
    month: 7,
    day: 14,
    weekday: 2,
    hour: 21,
    minute: 5,
    second: 9,
};

#[test]
fn set_datetime_bytes_24h() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H24).unwrap();
    assert_eq!(
        take(&mut rtc),
        vec![w(&[0x00, 0x09, 0x05, 0x21, 0x02, 0x14, 0x07, 0x31])]
    );
}

#[test]
fn set_datetime_bytes_12h() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H12).unwrap();
    // 21:05 is 9 PM: 12-hour bit, PM bit, 09.
    assert_eq!(
        take(&mut rtc),
        vec![w(&[0x00, 0x09, 0x05, 0x69, 0x02, 0x14, 0x07, 0x31])]
    );
    assert_eq!(rtc.hour_mode().unwrap(), HourMode::H12);
}

#[test]
fn datetime_read_is_one_write_read() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H24).unwrap();
    take(&mut rtc);
    assert_eq!(rtc.datetime().unwrap(), T);
    assert_eq!(
        take(&mut rtc),
        vec![wr(0x00, &[0x09, 0x05, 0x21, 0x02, 0x14, 0x07, 0x31])]
    );
}

#[test]
fn power_on_time_and_osf() {
    let mut rtc = rtc();
    assert_eq!(
        rtc.datetime().unwrap(),
        DateTime {
            year: 2000,
            month: 1,
            day: 1,
            weekday: 1,
            hour: 0,
            minute: 0,
            second: 0
        }
    );
    assert!(rtc.has_been_stopped().unwrap());
    take(&mut rtc);
    rtc.clear_has_been_stopped_flag().unwrap();
    // Read 88h, write EN32kHz kept, A2F and A1F written 1 (unchanged), OSF written 0.
    assert_eq!(take(&mut rtc), vec![wr(0x0F, &[0x88]), w(&[0x0F, 0x0B])]);
    assert!(!rtc.has_been_stopped().unwrap());
    rtc.i2c_mut().stop_oscillator();
    assert!(rtc.has_been_stopped().unwrap());
}

#[test]
fn century_rollover_reads_as_2100() {
    let mut rtc = rtc();
    let t = DateTime {
        year: 2099,
        month: 12,
        day: 31,
        weekday: 7,
        hour: 23,
        minute: 59,
        second: 59,
    };
    rtc.set_datetime(&t, HourMode::H12).unwrap();
    rtc.i2c_mut().advance_secs(1);
    let now = rtc.datetime().unwrap();
    assert_eq!((now.year, now.month, now.day, now.weekday), (2100, 1, 1, 1));
    assert_eq!((now.hour, now.minute, now.second), (0, 0, 0));
}

#[test]
fn leap_day_rollovers() {
    let mut rtc = rtc();
    for (year, next) in [
        (2024, (2, 29)),
        (2023, (3, 1)),
        (2000, (2, 29)),
        (2096, (2, 29)),
    ] {
        let t = DateTime {
            year,
            month: 2,
            day: 28,
            weekday: 1,
            hour: 23,
            minute: 59,
            second: 59,
        };
        rtc.set_datetime(&t, HourMode::H24).unwrap();
        rtc.i2c_mut().advance_secs(1);
        let now = rtc.datetime().unwrap();
        assert_eq!((now.year, now.month, now.day), (year, next.0, next.1));
    }
    // The driver accepts 29 February in a leap year, and the chip rolls it to 1 March.
    let leap_day = DateTime {
        year: 2028,
        month: 2,
        day: 29,
        weekday: 1,
        hour: 23,
        minute: 59,
        second: 59,
    };
    rtc.set_datetime(&leap_day, HourMode::H12).unwrap();
    rtc.i2c_mut().advance_secs(1);
    let now = rtc.datetime().unwrap();
    assert_eq!((now.month, now.day, now.weekday), (3, 1, 2));
}

#[test]
fn invalid_input_sends_nothing() {
    let mut rtc = rtc();
    let feb29_2031 = DateTime {
        month: 2,
        day: 29,
        ..T
    };
    assert_eq!(
        rtc.set_datetime(&feb29_2031, HourMode::H24),
        Err(Error::InvalidInput(Field::Day))
    );
    let cases = [
        (DateTime { year: 1999, ..T }, Field::Year),
        (DateTime { year: 2100, ..T }, Field::Year),
        (DateTime { month: 13, ..T }, Field::Month),
        (DateTime { day: 0, ..T }, Field::Day),
        (DateTime { weekday: 0, ..T }, Field::Weekday),
        (DateTime { weekday: 8, ..T }, Field::Weekday),
        (DateTime { hour: 24, ..T }, Field::Hour),
        (DateTime { minute: 60, ..T }, Field::Minute),
        (DateTime { second: 60, ..T }, Field::Second),
    ];
    for (t, field) in cases {
        assert_eq!(
            rtc.set_datetime(&t, HourMode::H24),
            Err(Error::InvalidInput(field))
        );
    }
    assert_eq!(
        rtc.set_alarm1(&Alarm1::Second { second: 60 }, HourMode::H24),
        Err(Error::InvalidInput(Field::Second))
    );
    assert_eq!(
        rtc.set_alarm2(
            &Alarm2::DateHourMinute {
                date: 32,
                hour: 0,
                minute: 0
            },
            HourMode::H24
        ),
        Err(Error::InvalidInput(Field::Day))
    );
    assert!(rtc.i2c().transactions().is_empty());
}

#[test]
fn corrupt_registers_are_reported() {
    let mut rtc = rtc();
    rtc.i2c_mut().poke(regs::SECONDS, 0x5A);
    assert_eq!(
        rtc.datetime(),
        Err(Error::InvalidRegister {
            register: 0x00,
            value: 0x5A
        })
    );
    rtc.i2c_mut().poke(regs::SECONDS, 0x00);
    rtc.i2c_mut().poke(regs::HOURS, 0x40); // 12-hour mode, hour 0
    assert_eq!(
        rtc.datetime(),
        Err(Error::InvalidRegister {
            register: 0x02,
            value: 0x40
        })
    );
    // Alarm 1 masks 0101 are not in Table 2.
    for (i, v) in [0x80u8, 0x00, 0x80, 0x01].into_iter().enumerate() {
        rtc.i2c_mut().poke(regs::ALARM1 + i as u8, v);
    }
    assert!(matches!(
        rtc.alarm1(),
        Err(Error::InvalidRegister { register: 0x0A, .. })
    ));
}

#[test]
fn simulator_rejection_reaches_the_caller() {
    let mut rtc = rtc();
    assert_eq!(
        rtc.write_register(regs::TEMP_MSB, 1),
        Err(Error::I2c(SimError::ReadOnlyRegister { name: "TEMP_MSB" }))
    );
    assert_eq!(
        rtc.write_register(regs::STATUS, regs::STATUS_BSY),
        Err(Error::I2c(SimError::ReadOnlyBits {
            name: "STATUS",
            bits: 0x04
        }))
    );
}

#[test]
fn alarm1_bytes_for_every_row_of_table_2() {
    let cases: [(Alarm1, [u8; 4]); 6] = [
        (Alarm1::EverySecond, [0x80, 0x80, 0x80, 0x80]),
        (Alarm1::Second { second: 42 }, [0x42, 0x80, 0x80, 0x80]),
        (
            Alarm1::MinuteSecond {
                minute: 17,
                second: 42,
            },
            [0x42, 0x17, 0x80, 0x80],
        ),
        (
            Alarm1::HourMinuteSecond {
                hour: 13,
                minute: 17,
                second: 42,
            },
            [0x42, 0x17, 0x13, 0x80],
        ),
        (
            Alarm1::DateHourMinuteSecond {
                date: 31,
                hour: 13,
                minute: 17,
                second: 42,
            },
            [0x42, 0x17, 0x13, 0x31],
        ),
        (
            Alarm1::WeekdayHourMinuteSecond {
                weekday: 6,
                hour: 13,
                minute: 17,
                second: 42,
            },
            [0x42, 0x17, 0x13, 0x46],
        ),
    ];
    for (alarm, bytes) in cases {
        let mut rtc = rtc();
        rtc.set_alarm1(&alarm, HourMode::H24).unwrap();
        let mut expected = vec![0x07];
        expected.extend_from_slice(&bytes);
        assert_eq!(take(&mut rtc), vec![w(&expected)], "{alarm:?}");
        assert_eq!(rtc.alarm1().unwrap(), alarm);
        assert_eq!(take(&mut rtc), vec![wr(0x07, &bytes)]);
    }
}

#[test]
fn alarm2_bytes_for_every_row_of_table_2() {
    let cases: [(Alarm2, [u8; 3]); 5] = [
        (Alarm2::EveryMinute, [0x80, 0x80, 0x80]),
        (Alarm2::Minute { minute: 30 }, [0x30, 0x80, 0x80]),
        (
            Alarm2::HourMinute {
                hour: 0,
                minute: 30,
            },
            [0x30, 0x00, 0x80],
        ),
        (
            Alarm2::DateHourMinute {
                date: 9,
                hour: 0,
                minute: 30,
            },
            [0x30, 0x00, 0x09],
        ),
        (
            Alarm2::WeekdayHourMinute {
                weekday: 1,
                hour: 0,
                minute: 30,
            },
            [0x30, 0x00, 0x41],
        ),
    ];
    for (alarm, bytes) in cases {
        let mut rtc = rtc();
        rtc.set_alarm2(&alarm, HourMode::H24).unwrap();
        let mut expected = vec![0x0B];
        expected.extend_from_slice(&bytes);
        assert_eq!(take(&mut rtc), vec![w(&expected)], "{alarm:?}");
        assert_eq!(rtc.alarm2().unwrap(), alarm);
    }
}

#[test]
fn alarm_hour_in_12h_mode() {
    let mut rtc = rtc();
    let a = Alarm1::HourMinuteSecond {
        hour: 0,
        minute: 0,
        second: 0,
    };
    rtc.set_alarm1(&a, HourMode::H12).unwrap();
    // Midnight is 12 AM: 12-hour bit and 12.
    assert_eq!(take(&mut rtc), vec![w(&[0x07, 0x00, 0x00, 0x52, 0x80])]);
    assert_eq!(rtc.alarm1().unwrap(), a);
}

#[test]
fn alarm1_fires_and_drives_int() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H24).unwrap();
    rtc.set_alarm1(
        &Alarm1::DateHourMinuteSecond {
            date: 14,
            hour: 21,
            minute: 5,
            second: 12,
        },
        HourMode::H24,
    )
    .unwrap();
    take(&mut rtc);
    rtc.enable_alarm_interrupts(true, false).unwrap();
    // Read control 1Ch, write INTCN | A1IE.
    assert_eq!(take(&mut rtc), vec![wr(0x0E, &[0x1C]), w(&[0x0E, 0x1D])]);
    rtc.i2c_mut().advance_secs(2);
    assert!(!rtc.alarm1_matched().unwrap());
    assert!(!rtc.i2c().interrupt_asserted());
    rtc.i2c_mut().advance_secs(1);
    assert!(rtc.alarm1_matched().unwrap());
    assert!(rtc.i2c().interrupt_asserted());
    take(&mut rtc);
    rtc.clear_alarm1_flag().unwrap();
    // Status 89h (OSF, EN32kHz, A1F): OSF written back as read, A2F as 1 (unchanged), A1F as 0.
    assert_eq!(take(&mut rtc), vec![wr(0x0F, &[0x89]), w(&[0x0F, 0x8A])]);
    assert!(!rtc.i2c().interrupt_asserted());
    assert!(rtc.has_been_stopped().unwrap());
}

#[test]
fn alarm2_fires_on_weekday() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H12).unwrap();
    rtc.set_alarm2(
        &Alarm2::WeekdayHourMinute {
            weekday: 3,
            hour: 7,
            minute: 0,
        },
        HourMode::H12,
    )
    .unwrap();
    rtc.enable_alarm_interrupts(false, true).unwrap();
    // From Tuesday 21:05:09 to Wednesday 07:00:00.
    let secs = (24 * 3600 - (21 * 3600 + 5 * 60 + 9)) + 7 * 3600;
    rtc.i2c_mut().advance_secs(secs - 1);
    assert!(!rtc.alarm2_matched().unwrap());
    rtc.i2c_mut().advance_secs(1);
    assert!(rtc.alarm2_matched().unwrap());
    assert!(!rtc.alarm1_matched().unwrap());
    assert!(rtc.i2c().interrupt_asserted());
}

#[test]
fn clearing_one_alarm_flag_keeps_the_other() {
    let mut rtc = rtc();
    rtc.set_alarm1(&Alarm1::EverySecond, HourMode::H24).unwrap();
    rtc.set_alarm2(&Alarm2::EveryMinute, HourMode::H24).unwrap();
    rtc.i2c_mut().advance_secs(60);
    assert!(rtc.alarm1_matched().unwrap() && rtc.alarm2_matched().unwrap());
    rtc.clear_alarm1_flag().unwrap();
    let s = rtc.status().unwrap();
    assert!(!s.alarm1() && s.alarm2() && s.oscillator_stopped() && s.output_32khz());
    rtc.clear_alarm2_flag().unwrap();
    assert!(!rtc.alarm2_matched().unwrap());
}

#[test]
fn temperature_conversion_and_quarter_degrees() {
    let mut rtc = rtc();
    rtc.i2c_mut().set_ambient_quarters(-41); // -10.25 C
    rtc.start_temperature_conversion().unwrap();
    assert_eq!(
        take(&mut rtc),
        vec![wr(0x0E, &[0x1C]), wr(0x0F, &[0x88]), w(&[0x0E, 0x3C])]
    );
    assert!(rtc.temperature_conversion_pending().unwrap());
    assert_eq!(
        rtc.start_temperature_conversion(),
        Err(Error::ConversionBusy)
    );
    // The refused start sent only the control read: CONV was already set.
    assert_eq!(take(&mut rtc), vec![wr(0x0E, &[0x3C]), wr(0x0E, &[0x3C])]);
    // Changing the control register mid-conversion must not ask for a second one.
    rtc.set_square_wave(Some(SquareWave::Hz1)).unwrap();
    rtc.i2c_mut().advance_ms(125);
    assert!(!rtc.temperature_conversion_pending().unwrap());
    take(&mut rtc);
    let t = rtc.temperature().unwrap();
    assert_eq!(take(&mut rtc), vec![wr(0x11, &[0xF5, 0xC0])]);
    // Two's complement: -11 in the MSB plus 3 quarters = -10.25 C.
    assert_eq!(t, Temperature(-41));
    assert_eq!(t.celsius(), -10.25);
}

#[test]
fn datasheet_temperature_example() {
    // 00011001 01b = +25.25 C ("Temperature Registers (11h–12h)").
    let t = Temperature::from_registers(0b0001_1001, 0b0100_0000);
    assert_eq!(t.celsius(), 25.25);
}

#[test]
fn aging_offset_round_trip_bytes() {
    let mut rtc = rtc();
    rtc.set_aging_offset(-5).unwrap();
    assert_eq!(rtc.aging_offset().unwrap(), -5);
    assert_eq!(take(&mut rtc), vec![w(&[0x10, 0xFB]), wr(0x10, &[0xFB])]);
}

#[test]
fn square_wave_and_32khz_control() {
    let mut rtc = rtc();
    assert_eq!(rtc.i2c().square_wave_hz(), None);
    rtc.set_square_wave(Some(SquareWave::Hz4096)).unwrap();
    assert_eq!(rtc.i2c().square_wave_hz(), Some(4096));
    assert_eq!(
        rtc.control().unwrap().square_wave_rate(),
        SquareWave::Hz4096
    );
    rtc.set_square_wave(Some(SquareWave::Hz1)).unwrap();
    assert_eq!(rtc.i2c().square_wave_hz(), Some(1));
    rtc.i2c_mut().set_battery_powered(true);
    assert_eq!(rtc.i2c().square_wave_hz(), None);
    rtc.set_battery_backed_square_wave(true).unwrap();
    assert_eq!(rtc.i2c().square_wave_hz(), Some(1));
    rtc.set_square_wave(None).unwrap();
    assert_eq!(rtc.i2c().square_wave_hz(), None);
    assert!(rtc.control().unwrap().interrupt_mode());

    assert!(rtc.i2c().output_32khz());
    take(&mut rtc);
    rtc.set_32khz_output(false).unwrap();
    // OSF written back as read (1), A2F and A1F as 1, EN32kHz 0.
    assert_eq!(take(&mut rtc), vec![wr(0x0F, &[0x88]), w(&[0x0F, 0x83])]);
    assert!(!rtc.i2c().output_32khz());
    // OSF survived the write.
    assert!(rtc.has_been_stopped().unwrap());
    rtc.clear_has_been_stopped_flag().unwrap();
    take(&mut rtc);
    rtc.set_32khz_output(true).unwrap();
    // OSF read 0 is written 0, never 1.
    assert_eq!(take(&mut rtc), vec![wr(0x0F, &[0x00]), w(&[0x0F, 0x0B])]);
    assert!(rtc.i2c().output_32khz());
}

#[test]
fn eosc_stops_the_clock_on_battery() {
    let mut rtc = rtc();
    rtc.clear_has_been_stopped_flag().unwrap();
    rtc.set_oscillator_on_battery(false).unwrap();
    assert!(rtc.control().unwrap().oscillator_stopped_on_battery());
    rtc.i2c_mut().set_battery_powered(true);
    rtc.i2c_mut().advance_secs(10);
    assert_eq!(rtc.datetime().unwrap().second, 0);
    assert!(rtc.has_been_stopped().unwrap());
    rtc.set_oscillator_on_battery(true).unwrap();
    rtc.i2c_mut().advance_secs(10);
    assert_eq!(rtc.datetime().unwrap().second, 10);
}

#[test]
fn set_hour_mode_converts_the_hour() {
    let mut rtc = rtc();
    rtc.set_datetime(&T, HourMode::H24).unwrap();
    take(&mut rtc);
    rtc.set_hour_mode(HourMode::H12).unwrap();
    assert_eq!(take(&mut rtc), vec![wr(0x02, &[0x21]), w(&[0x02, 0x69])]);
    assert_eq!(rtc.datetime().unwrap(), T);
    rtc.set_hour_mode(HourMode::H24).unwrap();
    assert_eq!(rtc.i2c().register(0x02), 0x21);
}

// ---- properties ----

/// Days since 2000-01-01, proleptic Gregorian (H. Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468 - 10_957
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
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The DateTime `secs` seconds after 2000-01-01 00:00:00, weekday 1 on 2000-01-01.
fn at(secs: i64) -> DateTime {
    let days = secs.div_euclid(86_400);
    let s = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    DateTime {
        year: y as u16,
        month: m as u8,
        day: d as u8,
        weekday: (days.rem_euclid(7) + 1) as u8,
        hour: (s / 3600) as u8,
        minute: (s / 60 % 60) as u8,
        second: (s % 60) as u8,
    }
}

fn mode() -> impl Strategy<Value = HourMode> {
    prop_oneof![Just(HourMode::H24), Just(HourMode::H12)]
}

const CENTURY_SECS: i64 = 36_525 * 86_400;

fn alarm1() -> impl Strategy<Value = Alarm1> {
    (0u8..60, 0u8..60, 0u8..24, 1u8..32, 1u8..8, 0..6).prop_map(|(s, m, h, d, w, k)| match k {
        0 => Alarm1::EverySecond,
        1 => Alarm1::Second { second: s },
        2 => Alarm1::MinuteSecond {
            minute: m,
            second: s,
        },
        3 => Alarm1::HourMinuteSecond {
            hour: h,
            minute: m,
            second: s,
        },
        4 => Alarm1::DateHourMinuteSecond {
            date: d,
            hour: h,
            minute: m,
            second: s,
        },
        _ => Alarm1::WeekdayHourMinuteSecond {
            weekday: w,
            hour: h,
            minute: m,
            second: s,
        },
    })
}

fn alarm2() -> impl Strategy<Value = Alarm2> {
    (0u8..60, 0u8..24, 1u8..32, 1u8..8, 0..5).prop_map(|(m, h, d, w, k)| match k {
        0 => Alarm2::EveryMinute,
        1 => Alarm2::Minute { minute: m },
        2 => Alarm2::HourMinute { hour: h, minute: m },
        3 => Alarm2::DateHourMinute {
            date: d,
            hour: h,
            minute: m,
        },
        _ => Alarm2::WeekdayHourMinute {
            weekday: w,
            hour: h,
            minute: m,
        },
    })
}

proptest! {
    #[test]
    fn bcd_round_trip(v in 0u8..100) {
        let b = bcd::encode(v).unwrap();
        prop_assert_eq!(b, ((v / 10) << 4) | (v % 10));
        prop_assert_eq!(bcd::decode(b), Some(v));
    }

    #[test]
    fn bcd_rejects_bad_nibbles(b in any::<u8>()) {
        let valid = b >> 4 <= 9 && b & 0xF <= 9;
        prop_assert_eq!(bcd::decode(b).is_some(), valid);
    }

    #[test]
    fn bcd_encode_rejects_over_99(v in 100u8..) {
        prop_assert_eq!(bcd::encode(v), None);
    }

    #[test]
    fn hour_round_trip(h in 0u8..24, m in mode()) {
        let reg = encode_hour(h, m);
        prop_assert_eq!(decode_hour(reg), Some((h, m)));
        if m == HourMode::H12 {
            let h12 = bcd::decode(reg & 0x1F).unwrap();
            prop_assert!((1..=12).contains(&h12));
            prop_assert_eq!(reg & 0x20 != 0, h >= 12);
        }
    }

    #[test]
    fn datetime_set_get_round_trip(secs in 0..CENTURY_SECS, m in mode()) {
        let t = at(secs);
        let mut rtc = rtc();
        rtc.set_datetime(&t, m).unwrap();
        prop_assert_eq!(rtc.datetime().unwrap(), t);
        prop_assert_eq!(rtc.hour_mode().unwrap(), m);
    }

    #[test]
    fn rollovers_match_the_calendar(
        secs in 0..CENTURY_SECS,
        step in 0i64..200_000,
        m in mode(),
    ) {
        let mut rtc = rtc();
        rtc.set_datetime(&at(secs), m).unwrap();
        rtc.i2c_mut().advance_secs(step as u64);
        prop_assert_eq!(rtc.datetime().unwrap(), at(secs + step));
        prop_assert_eq!(rtc.hour_mode().unwrap(), m);
    }

    #[test]
    fn rollovers_near_month_ends(
        month_index in 0i64..1200,
        before in 1i64..7200,
        after in 0i64..7200,
        m in mode(),
    ) {
        // Start up to two hours before the end of a month, end up to two hours after.
        let (y, mo) = (2000 + month_index / 12, month_index % 12 + 1);
        let (ny, nm) = if mo == 12 { (y + 1, 1) } else { (y, mo + 1) };
        let boundary = days_from_civil(ny, nm, 1) * 86_400;
        prop_assume!(boundary - before >= 0 && boundary < CENTURY_SECS);
        let mut rtc = rtc();
        rtc.set_datetime(&at(boundary - before), m).unwrap();
        rtc.i2c_mut().advance_secs((before + after) as u64);
        prop_assert_eq!(rtc.datetime().unwrap(), at(boundary + after));
    }

    #[test]
    fn hour_mode_switch_keeps_the_time(secs in 0..CENTURY_SECS, from in mode(), to in mode()) {
        let t = at(secs);
        let mut rtc = rtc();
        rtc.set_datetime(&t, from).unwrap();
        rtc.set_hour_mode(to).unwrap();
        prop_assert_eq!(rtc.datetime().unwrap(), t);
        prop_assert_eq!(rtc.hour_mode().unwrap(), to);
    }

    #[test]
    fn alarm_set_get_round_trip(a1 in alarm1(), a2 in alarm2(), m in mode()) {
        let mut rtc = rtc();
        rtc.set_alarm1(&a1, m).unwrap();
        rtc.set_alarm2(&a2, m).unwrap();
        prop_assert_eq!(rtc.alarm1().unwrap(), a1);
        prop_assert_eq!(rtc.alarm2().unwrap(), a2);
        prop_assert!(rtc.i2c().errors().is_empty());
    }

    #[test]
    fn temperature_round_trip(q in -512i16..512) {
        let mut rtc = rtc();
        rtc.i2c_mut().set_ambient_quarters(q);
        rtc.start_temperature_conversion().unwrap();
        rtc.i2c_mut().advance_ms(200);
        let t = rtc.temperature().unwrap();
        prop_assert_eq!(t.quarters(), q);
        prop_assert_eq!(t.celsius(), f32::from(q) * 0.25);
    }

    #[test]
    fn aging_round_trip(v in any::<i8>()) {
        let mut rtc = rtc();
        rtc.set_aging_offset(v).unwrap();
        prop_assert_eq!(rtc.aging_offset().unwrap(), v);
    }
}

/// An alarm flag clear writes OSF back as read: 1 stays 1 and 0 is written 0. The datasheet
/// says nothing about writing 1 to OSF ("Status Register (0Fh)", p. 14), so the driver never
/// does unless it read 1.
#[test]
fn alarm_flag_clear_writes_osf_as_read_and_never_clears_it() {
    for osf in [true, false] {
        let mut rtc = rtc();
        if !osf {
            rtc.clear_has_been_stopped_flag().unwrap();
        }
        rtc.set_alarm1(&Alarm1::EverySecond, HourMode::H24).unwrap();
        rtc.set_alarm2(&Alarm2::EveryMinute, HourMode::H24).unwrap();
        rtc.i2c_mut().advance_secs(60);
        take(&mut rtc);
        rtc.clear_alarm1_flag().unwrap();
        let osf_bit = if osf { 0x80 } else { 0x00 };
        // Read OSF?, EN32kHz, A2F, A1F; write OSF as read, EN32kHz, A2F 1, A1F 0.
        assert_eq!(
            take(&mut rtc),
            vec![wr(0x0F, &[osf_bit | 0x0B]), w(&[0x0F, osf_bit | 0x0A])]
        );
        rtc.clear_alarm2_flag().unwrap();
        assert_eq!(rtc.has_been_stopped().unwrap(), osf);
        assert!(!rtc.alarm1_matched().unwrap() && !rtc.alarm2_matched().unwrap());
    }
}

/// A conversion is refused while CONV is set even if BSY is not yet set; the datasheet says
/// BSY is unaffected for about 2 ms after CONV is written ("Control Register (0Eh)", p. 13).
#[test]
fn conversion_refused_while_conv_set_before_bsy() {
    let mut rtc = rtc();
    rtc.start_temperature_conversion().unwrap();
    // The simulator sets BSY at once; clear it to stand for the 2 ms window.
    let status = rtc.i2c().register(0x0F);
    rtc.i2c_mut().poke(0x0F, status & !0x04);
    take(&mut rtc);
    assert_eq!(
        rtc.start_temperature_conversion(),
        Err(Error::ConversionBusy)
    );
    assert_eq!(take(&mut rtc), vec![wr(0x0E, &[0x3C])]);
    assert!(rtc.i2c().errors().is_empty());
}
