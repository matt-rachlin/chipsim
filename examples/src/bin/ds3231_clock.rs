//! DS3231 set time and alarm against the simulator.
//!
//! Sets a fictional date and time, programs alarm 1 and alarm 2, lets the simulated clock run
//! across midnight and a month end, and reports when each alarm fires. Simulator only; no
//! hardware.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use ds3231::{Alarm1, Alarm2, DateTime, Ds3231, HourMode, SquareWave};
use ds3231_sim::{Ds3231Sim, Op};

fn show(t: &DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02} (day {}) {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.weekday, t.hour, t.minute, t.second
    )
}

fn main() {
    let mut rtc = Ds3231::new(Ds3231Sim::new());
    println!(
        "ds3231: power-on OSF={} time {}",
        rtc.has_been_stopped().expect("status"),
        show(&rtc.datetime().expect("read"))
    );

    // A fictional moment: 30 April 2031, 23:59:50, day 4, kept by the chip in 12-hour mode.
    let start = DateTime {
        year: 2031,
        month: 4,
        day: 30,
        weekday: 4,
        hour: 23,
        minute: 59,
        second: 50,
    };
    rtc.i2c_mut().take_transactions();
    rtc.set_datetime(&start, HourMode::H12).expect("set time");
    for t in rtc.i2c_mut().take_transactions() {
        if let Some(Op::Write(bytes)) = t.ops.first() {
            println!("ds3231: I2C write to {:#04x}: {:02X?}", t.address, bytes);
        }
    }
    rtc.clear_has_been_stopped_flag().expect("clear OSF");

    // Alarm 1 at 00:00:05 on date 1; alarm 2 every minute.
    rtc.set_alarm1(
        &Alarm1::DateHourMinuteSecond {
            date: 1,
            hour: 0,
            minute: 0,
            second: 5,
        },
        HourMode::H12,
    )
    .expect("alarm 1");
    rtc.set_alarm2(&Alarm2::EveryMinute, HourMode::H12)
        .expect("alarm 2");
    rtc.enable_alarm_interrupts(true, true).expect("interrupts");
    println!("ds3231: alarm1 = {:?}", rtc.alarm1().expect("read alarm 1"));
    println!("ds3231: alarm2 = {:?}", rtc.alarm2().expect("read alarm 2"));

    for _ in 0..16 {
        rtc.i2c_mut().advance_secs(1);
        let a1 = rtc.alarm1_matched().expect("A1F");
        let a2 = rtc.alarm2_matched().expect("A2F");
        if a1 || a2 {
            let now = rtc.datetime().expect("read");
            println!(
                "ds3231: {} A1F={} A2F={} INT asserted={}",
                show(&now),
                a1,
                a2,
                rtc.i2c().interrupt_asserted()
            );
            if a1 {
                rtc.clear_alarm1_flag().expect("clear A1F");
            }
            if a2 {
                rtc.clear_alarm2_flag().expect("clear A2F");
            }
        }
    }
    let now = rtc.datetime().expect("read");
    println!(
        "ds3231: after 16 s: {} in {:?}",
        show(&now),
        rtc.hour_mode().expect("mode")
    );

    // Temperature: the simulator's sensor is set to a fictional 23.75 C.
    rtc.i2c_mut().set_ambient_quarters(95);
    rtc.start_temperature_conversion().expect("convert");
    rtc.i2c_mut().advance_ms(125);
    let t = rtc.temperature().expect("temperature");
    println!(
        "ds3231: temperature {} C ({} quarter degrees)",
        t.celsius(),
        t.quarters()
    );

    rtc.set_aging_offset(-3).expect("aging");
    rtc.set_square_wave(Some(SquareWave::Hz1)).expect("sqw");
    println!(
        "ds3231: aging offset {}, square wave {} Hz, 32 kHz output {}",
        rtc.aging_offset().expect("aging"),
        rtc.i2c().square_wave_hz().unwrap_or(0),
        rtc.i2c().output_32khz()
    );
    println!(
        "ds3231: {} I2C transactions recorded, {} refused",
        rtc.i2c().transactions().len(),
        rtc.i2c().errors().len()
    );
}
