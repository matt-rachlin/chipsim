//! `no_std` driver for the Maxim DS3231 temperature-compensated real-time clock over I2C.
//!
//! The driver is written against `embedded-hal` 1.0 [`I2c`] and follows the DS3231 datasheet,
//! Maxim 19-5170 Rev 10 (3/15). The datasheet does not number its sections, so the
//! documentation cites its headings, figures, tables and page numbers.
//!
//! Testing: the driver has been exercised only against the `ds3231-sim` simulator in this
//! repository, never against a real chip.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)
//!
//! # Bus traffic
//!
//! Every register access is one `I2c` call at address [`regs::ADDRESS`]: a write of the word
//! address followed by the data for writes, and a write of the word address followed by a
//! repeated START and a read for reads (Figure 3, page 16, and Figure 5, page 17). Multi-byte values use the
//! chip's pointer auto-increment, so the time is written and read in one transaction and is
//! consistent ("Address Map", page 11).
//!
//! # Example
//!
//! ```
//! use ds3231::{Alarm1, DateTime, Ds3231, HourMode};
//! use ds3231_sim::Ds3231Sim;
//!
//! let mut rtc = Ds3231::new(Ds3231Sim::new());
//! // A fictional date.
//! let t = DateTime { year: 2031, month: 7, day: 14, weekday: 1, hour: 9, minute: 30, second: 0 };
//! rtc.set_datetime(&t, HourMode::H24).unwrap();
//! rtc.set_alarm1(&Alarm1::HourMinuteSecond { hour: 9, minute: 30, second: 5 }, HourMode::H24)
//!     .unwrap();
//! rtc.i2c_mut().advance_secs(5);
//! assert!(rtc.alarm1_matched().unwrap());
//! assert_eq!(rtc.datetime().unwrap().second, 5);
//! ```

#![no_std]

use core::fmt;

use embedded_hal::i2c::I2c;

pub mod regs;

use regs::*;

/// Binary-coded decimal conversion for the two-digit fields of Figure 1.
pub mod bcd {
    /// Encode 0..=99 as two BCD digits; `None` above 99.
    pub const fn encode(value: u8) -> Option<u8> {
        if value > 99 {
            None
        } else {
            Some(((value / 10) << 4) | (value % 10))
        }
    }

    /// Decode two BCD digits; `None` if either nibble is above 9.
    pub const fn decode(bcd: u8) -> Option<u8> {
        let (hi, lo) = (bcd >> 4, bcd & 0x0F);
        if hi > 9 || lo > 9 {
            None
        } else {
            Some(hi * 10 + lo)
        }
    }
}

/// The input field that was out of range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Field {
    /// Year outside 2000..=2099.
    Year,
    /// Month outside 1..=12.
    Month,
    /// Day of month outside 1..=days in that month, or alarm date outside 1..=31.
    Day,
    /// Day of week outside 1..=7.
    Weekday,
    /// Hour outside 0..=23.
    Hour,
    /// Minute outside 0..=59.
    Minute,
    /// Second outside 0..=59.
    Second,
}

/// Driver error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<E> {
    /// The I2C bus returned an error. With the simulator this carries its rejection of an
    /// illegal operation.
    I2c(E),
    /// A value passed to the driver was out of range; nothing was written.
    InvalidInput(Field),
    /// A register read back held a value that is not valid BCD, is out of range, or is an alarm
    /// mask combination not listed in Table 2.
    InvalidRegister {
        /// Register address.
        register: u8,
        /// Value read.
        value: u8,
    },
    /// CONV or BSY is set, so a conversion cannot be started ("Control Register (0Eh)",
    /// bit 5).
    ConversionBusy,
}

impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::I2c(e) => write!(f, "I2C error: {e:?}"),
            Error::InvalidInput(field) => write!(f, "{field:?} out of range"),
            Error::InvalidRegister { register, value } => {
                write!(
                    f,
                    "register {register:#04x} holds invalid value {value:#04x}"
                )
            }
            Error::ConversionBusy => write!(f, "temperature conversion busy"),
        }
    }
}

impl<E: fmt::Debug> core::error::Error for Error<E> {}

/// How the chip holds the hour ("Clock and Calendar", page 12). The driver's API always uses
/// 0..=23; the mode only changes the register encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum HourMode {
    /// 24-hour: bits 5 and 4 are the tens of hours.
    H24,
    /// 12-hour: bit 6 set, bit 5 is PM, bit 4 is the tens of hours, hours 1..=12.
    H12,
}

/// Calendar date and time of day. `hour` is always 0..=23, whatever the chip's [`HourMode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct DateTime {
    /// 2000..=2099 when setting. Reading returns 2100..=2199 if the century bit is set.
    pub year: u16,
    /// 1..=12.
    pub month: u8,
    /// 1..=days in the month.
    pub day: u8,
    /// Day of week, 1..=7. The meaning of each value is up to the application, but the chip
    /// increments it at midnight, so consecutive days must be consecutive values.
    pub weekday: u8,
    /// 0..=23.
    pub hour: u8,
    /// 0..=59.
    pub minute: u8,
    /// 0..=59.
    pub second: u8,
}

/// Days in `month` of `year` by the Gregorian rule. For 2000..=2099, the years the driver sets,
/// this agrees with the chip's leap-year compensation, which the datasheet says is valid up to
/// 2100 (Features, page 1).
pub const fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl DateTime {
    /// Check every field; returns the first one out of range.
    pub fn validate(&self) -> Result<(), Field> {
        if !(2000..=2099).contains(&self.year) {
            return Err(Field::Year);
        }
        if !(1..=12).contains(&self.month) {
            return Err(Field::Month);
        }
        if self.day < 1 || self.day > days_in_month(self.year, self.month) {
            return Err(Field::Day);
        }
        check_time(self.weekday, self.hour, self.minute, self.second)
    }
}

fn check_time(weekday: u8, hour: u8, minute: u8, second: u8) -> Result<(), Field> {
    if !(1..=7).contains(&weekday) {
        return Err(Field::Weekday);
    }
    if hour > 23 {
        return Err(Field::Hour);
    }
    if minute > 59 {
        return Err(Field::Minute);
    }
    if second > 59 {
        return Err(Field::Second);
    }
    Ok(())
}

/// Encode hour 0..=23 for an hours register (Figure 1, `02h`, `09h`, `0Ch`).
pub const fn encode_hour(hour: u8, mode: HourMode) -> u8 {
    match mode {
        HourMode::H24 => ((hour / 10) << 4) | (hour % 10),
        HourMode::H12 => {
            let pm = if hour >= 12 { HOURS_PM } else { 0 };
            let h = match hour % 12 {
                0 => 12,
                h => h,
            };
            HOURS_12H | pm | ((h / 10) << 4) | (h % 10)
        }
    }
}

/// Decode an hours register (bit 7 ignored) into hour 0..=23 and its mode. `None` if the BCD
/// or the range is invalid.
pub const fn decode_hour(reg: u8) -> Option<(u8, HourMode)> {
    if reg & HOURS_12H != 0 {
        let Some(h) = bcd::decode(reg & 0x1F) else {
            return None;
        };
        if h < 1 || h > 12 {
            return None;
        }
        let h = h % 12;
        Some((if reg & HOURS_PM != 0 { h + 12 } else { h }, HourMode::H12))
    } else {
        let Some(h) = bcd::decode(reg & 0x3F) else {
            return None;
        };
        if h > 23 {
            return None;
        }
        Some((h, HourMode::H24))
    }
}

/// Alarm 1 settings, one per row of Table 2 (page 12). Hours are 0..=23.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Alarm1 {
    /// Once per second (A1M4..A1M1 = 1111).
    EverySecond,
    /// When seconds match (1110).
    Second {
        /// 0..=59.
        second: u8,
    },
    /// When minutes and seconds match (1100).
    MinuteSecond {
        /// 0..=59.
        minute: u8,
        /// 0..=59.
        second: u8,
    },
    /// When hours, minutes and seconds match (1000).
    HourMinuteSecond {
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
        /// 0..=59.
        second: u8,
    },
    /// When date, hours, minutes and seconds match (0000, DY/DT = 0).
    DateHourMinuteSecond {
        /// 1..=31.
        date: u8,
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
        /// 0..=59.
        second: u8,
    },
    /// When day of week, hours, minutes and seconds match (0000, DY/DT = 1).
    WeekdayHourMinuteSecond {
        /// 1..=7.
        weekday: u8,
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
        /// 0..=59.
        second: u8,
    },
}

/// Alarm 2 settings, one per row of Table 2 (page 12). Alarm 2 has no seconds register and
/// fires at 00 seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Alarm2 {
    /// Once per minute at 00 seconds (A2M4..A2M2 = 111).
    EveryMinute,
    /// When minutes match (110).
    Minute {
        /// 0..=59.
        minute: u8,
    },
    /// When hours and minutes match (100).
    HourMinute {
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
    },
    /// When date, hours and minutes match (000, DY/DT = 0).
    DateHourMinute {
        /// 1..=31.
        date: u8,
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
    },
    /// When day of week, hours and minutes match (000, DY/DT = 1).
    WeekdayHourMinute {
        /// 1..=7.
        weekday: u8,
        /// 0..=23.
        hour: u8,
        /// 0..=59.
        minute: u8,
    },
}

/// A masked alarm field: mask bit set, value zero.
const MASKED: u8 = ALARM_MASK;

fn enc_bcd(v: u8, max: u8, field: Field) -> Result<u8, Field> {
    if v > max {
        return Err(field);
    }
    // `v <= 59` here, so the encoding exists.
    Ok(((v / 10) << 4) | (v % 10))
}

fn enc_hour(h: u8, mode: HourMode) -> Result<u8, Field> {
    if h > 23 {
        return Err(Field::Hour);
    }
    Ok(encode_hour(h, mode))
}

fn enc_date(d: u8) -> Result<u8, Field> {
    if !(1..=31).contains(&d) {
        return Err(Field::Day);
    }
    enc_bcd(d, 31, Field::Day)
}

fn enc_weekday(w: u8) -> Result<u8, Field> {
    if !(1..=7).contains(&w) {
        return Err(Field::Weekday);
    }
    Ok(ALARM_DY_DT | w)
}

impl Alarm1 {
    /// The four register values for `07h` to `0Ah`.
    pub fn encode(&self, mode: HourMode) -> Result<[u8; 4], Field> {
        let s = |v| enc_bcd(v, 59, Field::Second);
        let m = |v| enc_bcd(v, 59, Field::Minute);
        Ok(match *self {
            Alarm1::EverySecond => [MASKED; 4],
            Alarm1::Second { second } => [s(second)?, MASKED, MASKED, MASKED],
            Alarm1::MinuteSecond { minute, second } => [s(second)?, m(minute)?, MASKED, MASKED],
            Alarm1::HourMinuteSecond {
                hour,
                minute,
                second,
            } => [s(second)?, m(minute)?, enc_hour(hour, mode)?, MASKED],
            Alarm1::DateHourMinuteSecond {
                date,
                hour,
                minute,
                second,
            } => [
                s(second)?,
                m(minute)?,
                enc_hour(hour, mode)?,
                enc_date(date)?,
            ],
            Alarm1::WeekdayHourMinuteSecond {
                weekday,
                hour,
                minute,
                second,
            } => [
                s(second)?,
                m(minute)?,
                enc_hour(hour, mode)?,
                enc_weekday(weekday)?,
            ],
        })
    }
}

impl Alarm2 {
    /// The three register values for `0Bh` to `0Dh`.
    pub fn encode(&self, mode: HourMode) -> Result<[u8; 3], Field> {
        let m = |v| enc_bcd(v, 59, Field::Minute);
        Ok(match *self {
            Alarm2::EveryMinute => [MASKED; 3],
            Alarm2::Minute { minute } => [m(minute)?, MASKED, MASKED],
            Alarm2::HourMinute { hour, minute } => [m(minute)?, enc_hour(hour, mode)?, MASKED],
            Alarm2::DateHourMinute { date, hour, minute } => {
                [m(minute)?, enc_hour(hour, mode)?, enc_date(date)?]
            }
            Alarm2::WeekdayHourMinute {
                weekday,
                hour,
                minute,
            } => [m(minute)?, enc_hour(hour, mode)?, enc_weekday(weekday)?],
        })
    }
}

/// Square-wave frequency on INT/SQW, selected by RS2 and RS1 ("Control Register (0Eh)").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum SquareWave {
    /// 1 Hz (RS2 RS1 = 00).
    Hz1,
    /// 1.024 kHz (01).
    Hz1024,
    /// 4.096 kHz (10).
    Hz4096,
    /// 8.192 kHz (11), the power-on value.
    Hz8192,
}

impl SquareWave {
    const fn rs_bits(self) -> u8 {
        match self {
            SquareWave::Hz1 => 0,
            SquareWave::Hz1024 => CONTROL_RS1,
            SquareWave::Hz4096 => CONTROL_RS2,
            SquareWave::Hz8192 => CONTROL_RS2 | CONTROL_RS1,
        }
    }
}

/// The control register `0Eh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Control(pub u8);

impl Control {
    /// EOSC: the oscillator stops when on battery.
    pub const fn oscillator_stopped_on_battery(self) -> bool {
        self.0 & CONTROL_EOSC != 0
    }
    /// BBSQW: square wave continues on battery.
    pub const fn battery_backed_square_wave(self) -> bool {
        self.0 & CONTROL_BBSQW != 0
    }
    /// CONV: a user conversion is in progress.
    pub const fn converting(self) -> bool {
        self.0 & CONTROL_CONV != 0
    }
    /// RS2 and RS1 as a frequency.
    pub const fn square_wave_rate(self) -> SquareWave {
        match self.0 & (CONTROL_RS2 | CONTROL_RS1) {
            0 => SquareWave::Hz1,
            CONTROL_RS1 => SquareWave::Hz1024,
            CONTROL_RS2 => SquareWave::Hz4096,
            _ => SquareWave::Hz8192,
        }
    }
    /// INTCN: INT/SQW carries alarm interrupts rather than the square wave.
    pub const fn interrupt_mode(self) -> bool {
        self.0 & CONTROL_INTCN != 0
    }
    /// A1IE.
    pub const fn alarm1_interrupt_enabled(self) -> bool {
        self.0 & CONTROL_A1IE != 0
    }
    /// A2IE.
    pub const fn alarm2_interrupt_enabled(self) -> bool {
        self.0 & CONTROL_A2IE != 0
    }
}

/// The status register `0Fh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Status(pub u8);

impl Status {
    /// OSF: the oscillator is or was stopped; the time may be wrong.
    pub const fn oscillator_stopped(self) -> bool {
        self.0 & STATUS_OSF != 0
    }
    /// EN32kHz: the 32kHz pin is enabled.
    pub const fn output_32khz(self) -> bool {
        self.0 & STATUS_EN32KHZ != 0
    }
    /// BSY: a TCXO conversion is running.
    pub const fn busy(self) -> bool {
        self.0 & STATUS_BSY != 0
    }
    /// A2F.
    pub const fn alarm2(self) -> bool {
        self.0 & STATUS_A2F != 0
    }
    /// A1F.
    pub const fn alarm1(self) -> bool {
        self.0 & STATUS_A1F != 0
    }
}

/// Temperature in quarter degrees Celsius: the 10-bit two's complement code of
/// "Temperature Registers (11h–12h)" (page 15), resolution 0.25 C.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Temperature(pub i16);

impl Temperature {
    /// Decode the MSB at `11h` and the LSB at `12h` (fraction in bits 7 and 6).
    pub const fn from_registers(msb: u8, lsb: u8) -> Self {
        Self(((msb as i8 as i16) << 2) | ((lsb >> 6) as i16))
    }
    /// Quarter degrees Celsius.
    pub const fn quarters(self) -> i16 {
        self.0
    }
    /// Degrees Celsius.
    pub fn celsius(self) -> f32 {
        f32::from(self.0) / 4.0
    }
}

/// DS3231 driver.
pub struct Ds3231<I2C> {
    i2c: I2C,
}

type Res<T, I2C> = Result<T, Error<<I2C as embedded_hal::i2c::ErrorType>::Error>>;

impl<I2C: I2c> Ds3231<I2C> {
    /// Wrap an I2C bus.
    pub fn new(i2c: I2C) -> Self {
        Self { i2c }
    }

    /// Give the bus back.
    pub fn release(self) -> I2C {
        self.i2c
    }

    /// Borrow the bus.
    pub fn i2c(&self) -> &I2C {
        &self.i2c
    }

    /// Borrow the bus mutably.
    pub fn i2c_mut(&mut self) -> &mut I2C {
        &mut self.i2c
    }

    // ---- raw access (Figures 3 and 5) ----

    /// Read `buf.len()` registers starting at `register`. The pointer wraps from `12h` to
    /// `00h` ("Address Map").
    pub fn read_registers(&mut self, register: u8, buf: &mut [u8]) -> Res<(), I2C> {
        self.i2c
            .write_read(ADDRESS, &[register], buf)
            .map_err(Error::I2c)
    }

    /// Read one register.
    pub fn read_register(&mut self, register: u8) -> Res<u8, I2C> {
        let mut b = [0u8];
        self.read_registers(register, &mut b)?;
        Ok(b[0])
    }

    /// Write one register.
    pub fn write_register(&mut self, register: u8, value: u8) -> Res<(), I2C> {
        self.i2c
            .write(ADDRESS, &[register, value])
            .map_err(Error::I2c)
    }

    fn write_block<const N: usize>(&mut self, register: u8, data: [u8; N]) -> Res<(), I2C> {
        let mut buf = [0u8; 8];
        buf[0] = register;
        buf[1..=N].copy_from_slice(&data);
        self.i2c.write(ADDRESS, &buf[..=N]).map_err(Error::I2c)
    }

    // ---- time and date (Figure 1, "Clock and Calendar") ----

    /// Set the time and date in one write of `00h` to `06h`, with the hour in `mode`. Writing
    /// the seconds resets the chip's countdown chain, and the single transaction keeps the
    /// other registers within the one second the datasheet allows (page 12).
    pub fn set_datetime(&mut self, t: &DateTime, mode: HourMode) -> Res<(), I2C> {
        t.validate().map_err(Error::InvalidInput)?;
        let b = |v: u8| ((v / 10) << 4) | (v % 10);
        // validate() bounds year to 2000..=2099, so the century bit is 0.
        let yy = (t.year - 2000) as u8;
        self.write_block(
            SECONDS,
            [
                b(t.second),
                b(t.minute),
                encode_hour(t.hour, mode),
                t.weekday,
                b(t.day),
                b(t.month),
                b(yy),
            ],
        )
    }

    /// Read the time and date in one read of `00h` to `06h`.
    pub fn datetime(&mut self) -> Res<DateTime, I2C> {
        let mut r = [0u8; 7];
        self.read_registers(SECONDS, &mut r)?;
        let bad = |register: u8| Error::InvalidRegister {
            register,
            value: r[usize::from(register)],
        };
        let field = |register: u8, mask: u8, lo: u8, hi: u8| -> Result<u8, _> {
            match bcd::decode(r[usize::from(register)] & mask) {
                Some(v) if (lo..=hi).contains(&v) => Ok(v),
                _ => Err(bad(register)),
            }
        };
        let second = field(SECONDS, 0x7F, 0, 59)?;
        let minute = field(MINUTES, 0x7F, 0, 59)?;
        let (hour, _) = decode_hour(r[2] & 0x7F).ok_or(bad(HOURS))?;
        let weekday = r[3] & 0x07;
        if weekday == 0 {
            return Err(bad(DAY));
        }
        let day = field(DATE, 0x3F, 1, 31)?;
        let month = field(MONTH, 0x1F, 1, 12)?;
        let yy = field(YEAR, 0xFF, 0, 99)?;
        let century = if r[5] & MONTH_CENTURY != 0 { 100 } else { 0 };
        Ok(DateTime {
            year: 2000 + century + u16::from(yy),
            month,
            day,
            weekday,
            hour,
            minute,
            second,
        })
    }

    /// The hour mode the chip is in (hours register bit 6).
    pub fn hour_mode(&mut self) -> Res<HourMode, I2C> {
        let h = self.read_register(HOURS)?;
        Ok(if h & HOURS_12H != 0 {
            HourMode::H12
        } else {
            HourMode::H24
        })
    }

    /// Re-encode the current hour in `mode`. The read and the write are separate transactions;
    /// if the hour rolls over between them the change is lost, so call this away from the top
    /// of the hour or set the whole time with [`set_datetime`](Self::set_datetime).
    pub fn set_hour_mode(&mut self, mode: HourMode) -> Res<(), I2C> {
        let reg = self.read_register(HOURS)?;
        let (hour, _) = decode_hour(reg & 0x7F).ok_or(Error::InvalidRegister {
            register: HOURS,
            value: reg,
        })?;
        self.write_register(HOURS, encode_hour(hour, mode))
    }

    // ---- alarms (Figure 1, Table 2, "Alarms") ----

    /// Program alarm 1 (`07h` to `0Ah`) in one write. Does not touch A1IE or A1F.
    pub fn set_alarm1(&mut self, alarm: &Alarm1, mode: HourMode) -> Res<(), I2C> {
        let regs = alarm.encode(mode).map_err(Error::InvalidInput)?;
        self.write_block(ALARM1, regs)
    }

    /// Program alarm 2 (`0Bh` to `0Dh`) in one write. Does not touch A2IE or A2F.
    pub fn set_alarm2(&mut self, alarm: &Alarm2, mode: HourMode) -> Res<(), I2C> {
        let regs = alarm.encode(mode).map_err(Error::InvalidInput)?;
        self.write_block(ALARM2, regs)
    }

    /// Read alarm 1 back. Hours come back as 0..=23.
    pub fn alarm1(&mut self) -> Res<Alarm1, I2C> {
        let mut r = [0u8; 4];
        self.read_registers(ALARM1, &mut r)?;
        let masks = r.iter().rev().fold(0u8, |m, v| (m << 1) | (v >> 7));
        let d = Decoder {
            base: ALARM1,
            r: &r,
        };
        Ok(match masks {
            0b1111 => Alarm1::EverySecond,
            0b1110 => Alarm1::Second { second: d.sm(0)? },
            0b1100 => Alarm1::MinuteSecond {
                minute: d.sm(1)?,
                second: d.sm(0)?,
            },
            0b1000 => Alarm1::HourMinuteSecond {
                hour: d.hour(2)?,
                minute: d.sm(1)?,
                second: d.sm(0)?,
            },
            0b0000 if r[3] & ALARM_DY_DT != 0 => Alarm1::WeekdayHourMinuteSecond {
                weekday: d.weekday(3)?,
                hour: d.hour(2)?,
                minute: d.sm(1)?,
                second: d.sm(0)?,
            },
            0b0000 => Alarm1::DateHourMinuteSecond {
                date: d.date(3)?,
                hour: d.hour(2)?,
                minute: d.sm(1)?,
                second: d.sm(0)?,
            },
            _ => return Err(d.bad(3)),
        })
    }

    /// Read alarm 2 back. Hours come back as 0..=23.
    pub fn alarm2(&mut self) -> Res<Alarm2, I2C> {
        let mut r = [0u8; 3];
        self.read_registers(ALARM2, &mut r)?;
        let masks = r.iter().rev().fold(0u8, |m, v| (m << 1) | (v >> 7));
        let d = Decoder {
            base: ALARM2,
            r: &r,
        };
        Ok(match masks {
            0b111 => Alarm2::EveryMinute,
            0b110 => Alarm2::Minute { minute: d.sm(0)? },
            0b100 => Alarm2::HourMinute {
                hour: d.hour(1)?,
                minute: d.sm(0)?,
            },
            0b000 if r[2] & ALARM_DY_DT != 0 => Alarm2::WeekdayHourMinute {
                weekday: d.weekday(2)?,
                hour: d.hour(1)?,
                minute: d.sm(0)?,
            },
            0b000 => Alarm2::DateHourMinute {
                date: d.date(2)?,
                hour: d.hour(1)?,
                minute: d.sm(0)?,
            },
            _ => return Err(d.bad(2)),
        })
    }

    /// Set INTCN and choose which alarms drive INT/SQW (A1IE, A2IE). Disables the square wave.
    pub fn enable_alarm_interrupts(&mut self, alarm1: bool, alarm2: bool) -> Res<(), I2C> {
        self.update_control(|c| {
            let mut c = (c | CONTROL_INTCN) & !(CONTROL_A1IE | CONTROL_A2IE);
            if alarm1 {
                c |= CONTROL_A1IE;
            }
            if alarm2 {
                c |= CONTROL_A2IE;
            }
            c
        })
    }

    /// True if A1F is set: the time matched alarm 1.
    pub fn alarm1_matched(&mut self) -> Res<bool, I2C> {
        Ok(self.status()?.alarm1())
    }

    /// True if A2F is set: the time matched alarm 2.
    pub fn alarm2_matched(&mut self) -> Res<bool, I2C> {
        Ok(self.status()?.alarm2())
    }

    /// Clear A1F, leaving the other flags as they are.
    pub fn clear_alarm1_flag(&mut self) -> Res<(), I2C> {
        self.clear_status_flags(STATUS_A1F)
    }

    /// Clear A2F, leaving the other flags as they are.
    pub fn clear_alarm2_flag(&mut self) -> Res<(), I2C> {
        self.clear_status_flags(STATUS_A2F)
    }

    // ---- control and status ("Control Register (0Eh)", "Status Register (0Fh)") ----

    /// Read the control register.
    pub fn control(&mut self) -> Res<Control, I2C> {
        Ok(Control(self.read_register(CONTROL)?))
    }

    /// Write the control register. CONV is always written as 0, so this never starts a
    /// conversion; use [`start_temperature_conversion`](Self::start_temperature_conversion).
    pub fn set_control(&mut self, control: Control) -> Res<(), I2C> {
        self.write_register(CONTROL, control.0 & !CONTROL_CONV)
    }

    fn update_control(&mut self, f: impl FnOnce(u8) -> u8) -> Res<(), I2C> {
        let c = self.read_register(CONTROL)?;
        // Never write CONV back as 1: during a conversion that would ask for a second one.
        self.write_register(CONTROL, f(c & !CONTROL_CONV) & !CONTROL_CONV)
    }

    /// Read the status register.
    pub fn status(&mut self) -> Res<Status, I2C> {
        Ok(Status(self.read_register(STATUS)?))
    }

    /// Write the status register so that the flags in `clear` become 0 and nothing else
    /// changes ("Status Register (0Fh)", p. 14):
    ///
    /// - A1F and A2F not in `clear` are written as 1. The datasheet says a 1 written to either
    ///   leaves it unchanged, so an alarm that fires between the read and the write is not lost.
    /// - OSF not in `clear` is written back as read. The datasheet says only that OSF stays 1
    ///   until written 0; it does not say what writing 1 does, so the driver never writes a 1
    ///   to OSF that it did not read. If the oscillator stops between the read and the write
    ///   while OSF read 0, that new OSF is cleared; the two transactions cannot avoid this.
    /// - EN32kHz is written back as read; BSY is read-only and is written as 0.
    fn clear_status_flags(&mut self, clear: u8) -> Res<(), I2C> {
        let s = self.read_register(STATUS)?;
        self.write_status(s, clear)
    }

    /// Write `read` back with the flags in `clear` cleared, following
    /// [`clear_status_flags`](Self::clear_status_flags).
    fn write_status(&mut self, read: u8, clear: u8) -> Res<(), I2C> {
        let keep = (read & (STATUS_OSF | STATUS_EN32KHZ)) | STATUS_A2F | STATUS_A1F;
        self.write_register(STATUS, keep & !clear)
    }

    /// True if OSF is set: the oscillator stopped at some point and the time may be wrong
    /// (it is also set at first power-on).
    pub fn has_been_stopped(&mut self) -> Res<bool, I2C> {
        Ok(self.status()?.oscillator_stopped())
    }

    /// Clear OSF after setting the time.
    pub fn clear_has_been_stopped_flag(&mut self) -> Res<(), I2C> {
        self.clear_status_flags(STATUS_OSF)
    }

    /// Enable or disable the 32.768 kHz output on the 32kHz pin (EN32kHz). Reads the status
    /// register first and writes it back clearing no flag: OSF as read (the datasheet does not
    /// say what writing 1 to OSF does), A2F and A1F as 1 (which leaves them unchanged, p. 14),
    /// BSY as 0.
    pub fn set_32khz_output(&mut self, enable: bool) -> Res<(), I2C> {
        let s = self.read_register(STATUS)?;
        let s = if enable {
            s | STATUS_EN32KHZ
        } else {
            s & !STATUS_EN32KHZ
        };
        self.write_status(s, 0)
    }

    /// Output a square wave on INT/SQW (`Some`, INTCN = 0) or switch INT/SQW to alarm
    /// interrupts (`None`, INTCN = 1).
    pub fn set_square_wave(&mut self, rate: Option<SquareWave>) -> Res<(), I2C> {
        self.update_control(|c| match rate {
            Some(r) => (c & !(CONTROL_RS2 | CONTROL_RS1 | CONTROL_INTCN)) | r.rs_bits(),
            None => c | CONTROL_INTCN,
        })
    }

    /// Keep the square wave running on battery (BBSQW).
    pub fn set_battery_backed_square_wave(&mut self, enable: bool) -> Res<(), I2C> {
        self.update_control(|c| {
            if enable {
                c | CONTROL_BBSQW
            } else {
                c & !CONTROL_BBSQW
            }
        })
    }

    /// Choose whether the oscillator runs on battery (EOSC is the inverse: 0 runs). On VCC the
    /// oscillator always runs.
    pub fn set_oscillator_on_battery(&mut self, run: bool) -> Res<(), I2C> {
        self.update_control(|c| {
            if run {
                c & !CONTROL_EOSC
            } else {
                c | CONTROL_EOSC
            }
        })
    }

    // ---- temperature and aging ----

    /// Read the temperature registers `11h` and `12h` in one read.
    pub fn temperature(&mut self) -> Res<Temperature, I2C> {
        let mut r = [0u8; 2];
        self.read_registers(TEMP_MSB, &mut r)?;
        Ok(Temperature::from_registers(r[0], r[1]))
    }

    /// Start a temperature conversion by setting CONV. Fails with [`Error::ConversionBusy`] if
    /// CONV is already set (a user conversion is running; the datasheet says BSY may not show
    /// it for about 2 ms) or if BSY is set, as the datasheet asks the host to check first
    /// ("Control Register (0Eh)", p. 13). Poll
    /// [`temperature_conversion_pending`](Self::temperature_conversion_pending) for the end.
    pub fn start_temperature_conversion(&mut self) -> Res<(), I2C> {
        let c = self.read_register(CONTROL)?;
        if c & CONTROL_CONV != 0 || self.status()?.busy() {
            return Err(Error::ConversionBusy);
        }
        self.write_register(CONTROL, c | CONTROL_CONV)
    }

    /// True while CONV is set: the user conversion has not finished.
    pub fn temperature_conversion_pending(&mut self) -> Res<bool, I2C> {
        Ok(self.control()?.converting())
    }

    /// Read the aging offset (two's complement, "Aging Offset (10h)").
    pub fn aging_offset(&mut self) -> Res<i8, I2C> {
        Ok(self.read_register(AGING_OFFSET)? as i8)
    }

    /// Write the aging offset ("Aging Offset (10h)", p. 14). Positive values add capacitance
    /// and slow the oscillator; negative values speed it up. The chip applies the register
    /// during a user conversion, or during an automatic conversion when the temperature has
    /// changed since the previous one. To apply it at once, call
    /// [`start_temperature_conversion`](Self::start_temperature_conversion) afterwards.
    pub fn set_aging_offset(&mut self, offset: i8) -> Res<(), I2C> {
        self.write_register(AGING_OFFSET, offset as u8)
    }
}

/// Decodes alarm fields from a block read starting at `base`.
struct Decoder<'a> {
    base: u8,
    r: &'a [u8],
}

impl Decoder<'_> {
    fn bad<E>(&self, i: usize) -> Error<E> {
        Error::InvalidRegister {
            register: self.base + i as u8,
            value: self.r[i],
        }
    }
    fn sm<E>(&self, i: usize) -> Result<u8, Error<E>> {
        match bcd::decode(self.r[i] & 0x7F) {
            Some(v) if v <= 59 => Ok(v),
            _ => Err(self.bad(i)),
        }
    }
    fn hour<E>(&self, i: usize) -> Result<u8, Error<E>> {
        decode_hour(self.r[i] & 0x7F)
            .map(|(h, _)| h)
            .ok_or(self.bad(i))
    }
    fn date<E>(&self, i: usize) -> Result<u8, Error<E>> {
        match bcd::decode(self.r[i] & 0x3F) {
            Some(v) if (1..=31).contains(&v) => Ok(v),
            _ => Err(self.bad(i)),
        }
    }
    fn weekday<E>(&self, i: usize) -> Result<u8, Error<E>> {
        match self.r[i] & 0x3F {
            v @ 1..=7 => Ok(v),
            _ => Err(self.bad(i)),
        }
    }
}
