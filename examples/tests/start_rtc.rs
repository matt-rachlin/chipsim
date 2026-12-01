//! Tests of the README's `start_rtc` snippet against the DS3231 simulator. Simulator only; no
//! hardware. Dates are fictional.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use chipsim_examples::start_rtc;
use ds3231::{Alarm1, DateTime, Ds3231, HourMode, encode_hour};
use ds3231_sim::Ds3231Sim;

const NOW: DateTime = DateTime {
    year: 2031,
    month: 3,
    day: 9,
    weekday: 1,
    hour: 6,
    minute: 59,
    second: 50,
};

/// A running clock in `mode` at 06:59:50, OSF clear, and a stale A1F left set by an earlier
/// every-second alarm with A1IE off.
fn running_clock_with_stale_a1f(mode: HourMode) -> Ds3231Sim {
    let mut rtc = Ds3231::new(Ds3231Sim::new());
    rtc.set_datetime(&NOW, mode).unwrap();
    rtc.clear_has_been_stopped_flag().unwrap();
    rtc.set_alarm1(&Alarm1::EverySecond, HourMode::H24).unwrap();
    rtc.i2c_mut().advance_secs(1);
    assert!(rtc.alarm1_matched().unwrap(), "stale A1F is set");
    assert!(!rtc.i2c().interrupt_asserted(), "A1IE is off");
    rtc.release()
}

/// The scratch test from the review: the stale A1F must not assert INT when `start_rtc`
/// enables the interrupt; INT asserts only when 07:00:00 is reached.
#[test]
fn start_rtc_does_not_fire_on_a_stale_alarm_flag() {
    for mode in [HourMode::H24, HourMode::H12] {
        let sim = running_clock_with_stale_a1f(mode);
        // OSF is clear, so start_rtc must leave the time alone.
        let other = DateTime { hour: 12, ..NOW };
        let mut rtc = start_rtc(sim, &other).unwrap();
        assert!(
            !rtc.i2c().interrupt_asserted(),
            "{mode:?}: INT right after start"
        );
        assert!(!rtc.alarm1_matched().unwrap());
        rtc.i2c_mut().advance_secs(8); // 06:59:59
        assert!(
            !rtc.i2c().interrupt_asserted(),
            "{mode:?}: INT before 07:00"
        );
        rtc.i2c_mut().advance_secs(1); // 07:00:00
        assert!(rtc.i2c().interrupt_asserted(), "{mode:?}: INT at 07:00");
        assert_eq!(rtc.datetime().unwrap().hour, 7);
    }
}

/// The alarm hour is written in the hour mode the clock is in.
#[test]
fn start_rtc_arms_the_alarm_in_the_chip_hour_mode() {
    for mode in [HourMode::H24, HourMode::H12] {
        let sim = running_clock_with_stale_a1f(mode);
        let rtc = start_rtc(sim, &NOW).unwrap();
        // Alarm 1 hours register, 09h, bit 7 (A1M3) clear.
        assert_eq!(rtc.i2c().register(0x09), encode_hour(7, mode), "{mode:?}");
    }
}

/// With OSF set the clock is set from `now` in 24-hour mode and the alarm follows.
#[test]
fn start_rtc_sets_a_stopped_clock() {
    let rtc = start_rtc(Ds3231Sim::new(), &NOW).unwrap();
    assert_eq!(rtc.i2c().register(0x09), encode_hour(7, HourMode::H24));
    let mut rtc = rtc;
    assert!(!rtc.has_been_stopped().unwrap());
    assert_eq!(rtc.datetime().unwrap(), NOW);
}
