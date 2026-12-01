//! Host examples for chipsim. Each binary in `src/bin` runs a driver against its simulator and
//! prints what happened; nothing here touches hardware. Run them with
//! `cargo run -p chipsim-examples --bin <name>`.
//!
//! The functions below are the README's "on a real MCU" snippets. They are generic over the
//! `embedded-hal` 1.0 traits, so the compiler checks them here, but they have never been run on
//! hardware.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use ds3231::{Alarm1, DateTime, Ds3231, HourMode};
use embedded_hal::delay::DelayNs;
use embedded_hal::i2c::I2c;
use embedded_hal::spi::SpiDevice;
use enc28j60::{Config, Enc28j60};

/// Set the clock if it lost time, then arm a daily 07:00:00 alarm on INT/SQW. The alarm is
/// written in the hour mode the chip is in, and a stale A1F is cleared before the interrupt is
/// enabled, so INT asserts only when the alarm is due. Untested on hardware.
pub fn start_rtc<I: I2c>(i2c: I, now: &DateTime) -> Result<Ds3231<I>, ds3231::Error<I::Error>> {
    let mut rtc = Ds3231::new(i2c);
    if rtc.has_been_stopped()? {
        rtc.set_datetime(now, HourMode::H24)?;
        rtc.clear_has_been_stopped_flag()?;
    }
    let daily = Alarm1::HourMinuteSecond {
        hour: 7,
        minute: 0,
        second: 0,
    };
    let mode = rtc.hour_mode()?;
    rtc.set_alarm1(&daily, mode)?;
    rtc.clear_alarm1_flag()?;
    rtc.enable_alarm_interrupts(true, false)?;
    Ok(rtc)
}

/// Bring up the Ethernet controller and send one frame. Untested on hardware.
pub fn start_ethernet<S: SpiDevice, D: DelayNs>(
    spi: S,
    delay: &mut D,
    mac: [u8; 6],
    frame: &[u8],
) -> Result<Enc28j60<S>, enc28j60::Error<S::Error>> {
    let mut eth = Enc28j60::new(spi);
    eth.init(delay, &Config::new(mac))?;
    eth.send(frame)?;
    Ok(eth)
}
