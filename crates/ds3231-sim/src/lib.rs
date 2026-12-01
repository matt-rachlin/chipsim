//! Register-level simulator of the Maxim DS3231 real-time clock, for testing drivers on the host.
//!
//! [`Ds3231Sim`] implements `embedded-hal` 1.0 [`I2c`]. It answers at the 7-bit address
//! `1101000` (`68h`) and models, from the DS3231 datasheet (Maxim 19-5170, Rev 10, 3/15):
//!
//! - the 19 registers `00h` to `12h` of Figure 1, with the fixed-zero bits, the clear-only
//!   status flags and the read-only temperature registers ([`regmap`]);
//! - the register pointer: set by the first byte of a write, auto-incremented after every data
//!   byte, wrapping from `12h` to `00h` ("Address Map"; Figures 3 to 5);
//! - the user buffer: reads of the time registers come from a copy taken at every START and
//!   repeated START and when the pointer wraps to `00h` ("Address Map");
//! - the clock and calendar in BCD, in 12- or 24-hour mode, with month ends, leap years, the
//!   century bit and the day of week ("Clock and Calendar"), advanced only by the test through
//!   [`Ds3231Sim::advance_ms`]; writing the seconds register resets the sub-second countdown;
//! - alarms 1 and 2 with every mask combination of Table 2, setting A1F and A2F on the
//!   once-per-second update, and the INT/SQW pin as INTCN, A1IE and A2IE select ("Alarms",
//!   "Control Register (0Eh)");
//! - the oscillator stop flag: set at power-on, when the test stops the oscillator, and when
//!   EOSC is set while on battery ("Status Register (0Fh)"); the host clears it by writing 0,
//!   and a written 1 leaves it unchanged, as for A1F and A2F (that last part is
//!   UNVERIFIED against datasheet: page 14 states it for A1F and A2F only);
//! - temperature conversions: automatic every 64 s and user-started with CONV, which keeps CONV
//!   and BSY set for the conversion time ("Control Register (0Eh)", "Temperature Registers").
//!
//! It is stricter than the chip. Operations the datasheet calls illegal or undefined, or that
//! the chip silently ignores but that indicate a driver bug, are refused with a [`SimError`] and
//! leave the registers as they were: see that type for the list. Every transaction is recorded
//! with its exact bytes, refused or not, so tests can assert on the bus traffic.
//!
//! Not modelled: bus timing, clock stretching, the 2 ms BSY delay after CONV, BSY during the
//! automatic 64 s conversion, the power-on temperature conversion, oscillator start-up time, the
//! reset pin, the frequency effect of the aging offset and the INT/SQW pin while on battery
//! (except BBSQW for the square wave). The simulator has not been compared with a real chip.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use embedded_hal::i2c::{ErrorKind, ErrorType, I2c, NoAcknowledgeSource, Operation};

pub mod regmap;

use regmap::{LAST, REG_COUNT, REGS, addr, bit};

/// The DS3231's 7-bit I2C address, `1101000` (Figures 3 to 5).
pub const ADDRESS: u8 = 0x68;

/// Default conversion time: the typical tCONV of 125 ms from the Electrical Characteristics
/// table. The maximum there is 200 ms.
pub const DEFAULT_CONVERSION_MS: u32 = 125;

/// Interval between automatic temperature conversions ("Temperature Registers (11h–12h)").
pub const AUTO_CONVERSION_MS: u64 = 64_000;

/// Which alarm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alarm {
    /// Alarm 1, registers `07h` to `0Ah`.
    One,
    /// Alarm 2, registers `0Bh` to `0Dh`.
    Two,
}

/// An operation the simulator refused. The transaction that caused it returns this error, is
/// still recorded, and changes no register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimError {
    /// The transaction was addressed to another device. The chip would not acknowledge.
    Nack {
        /// 7-bit address used.
        address: u8,
    },
    /// The pointer byte was above `12h`. The datasheet defines no register there and does not
    /// say what the chip does with such a pointer (UNVERIFIED against datasheet); the simulator
    /// refuses it.
    BadPointer(u8),
    /// Write to a read-only register (the temperature registers).
    ReadOnlyRegister {
        /// Register name.
        name: &'static str,
    },
    /// A write would set a bit shown as `0` in Figure 1, or the read-only BSY bit.
    ReadOnlyBits {
        /// Register name.
        name: &'static str,
        /// Offending bits.
        bits: u8,
    },
    /// The value is not valid BCD or is out of the range in Figure 1 (see "Clock and
    /// Calendar", p. 12, on time and date entries outside these ranges).
    IllegalValue {
        /// Register name.
        name: &'static str,
        /// Value written.
        value: u8,
    },
    /// The date does not exist in that month and year (for example 30 February).
    IllegalDate {
        /// Date of month.
        date: u8,
        /// Month.
        month: u8,
        /// Two-digit year.
        year: u8,
    },
    /// The mask bits of an alarm form a combination not listed in Table 2 (see "Alarms",
    /// p. 12, on such combinations).
    IllegalAlarmMask {
        /// The alarm.
        alarm: Alarm,
        /// Mask bits, A1M1 (or A2M2) in bit 0.
        masks: u8,
    },
    /// CONV was set while BSY was set. The datasheet asks the host to check BSY first.
    ConversionBusy,
}

impl core::fmt::Display for SimError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SimError {}

impl embedded_hal::i2c::Error for SimError {
    fn kind(&self) -> ErrorKind {
        match self {
            SimError::Nack { .. } => ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address),
            _ => ErrorKind::Other,
        }
    }
}

/// One operation of a recorded transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Bytes the host wrote.
    Write(Vec<u8>),
    /// Bytes the simulator returned.
    Read(Vec<u8>),
}

/// One `I2c::transaction` call: START, the address, the operations, STOP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    /// 7-bit address.
    pub address: u8,
    /// Operations in order.
    pub ops: Vec<Op>,
}

/// Snapshot of the visible state, used to stage a transaction and roll it back on error.
#[derive(Clone, Debug)]
struct Regs {
    r: [u8; REG_COUNT],
    pointer: u8,
}

/// The simulated DS3231.
#[derive(Clone, Debug)]
pub struct Ds3231Sim {
    regs: Regs,
    /// User buffer for `00h` to `06h`.
    buffer: [u8; 7],
    /// Milliseconds into the current second.
    sub_ms: u32,
    /// Milliseconds since the last automatic conversion.
    auto_ms: u64,
    /// Remaining time of a user conversion, if one is running.
    conversion_left: Option<u32>,
    conversion_ms: u32,
    /// Temperature the sensor would measure, in quarter degrees Celsius.
    ambient_quarters: i16,
    oscillator_stopped: bool,
    on_battery: bool,
    log: Vec<Transaction>,
    errors: Vec<SimError>,
}

impl Default for Ds3231Sim {
    fn default() -> Self {
        Self::new()
    }
}

impl Ds3231Sim {
    /// A chip just after power-on: 01/01/00, day 1, 00:00:00 in 24-hour mode, OSF set.
    pub fn new() -> Self {
        let mut r = [0u8; REG_COUNT];
        for (slot, reg) in r.iter_mut().zip(REGS.iter()) {
            *slot = reg.reset;
        }
        let mut sim = Self {
            regs: Regs { r, pointer: 0 },
            buffer: [0; 7],
            sub_ms: 0,
            auto_ms: 0,
            conversion_left: None,
            conversion_ms: DEFAULT_CONVERSION_MS,
            ambient_quarters: 0,
            oscillator_stopped: false,
            on_battery: false,
            log: Vec::new(),
            errors: Vec::new(),
        };
        sim.sync_buffer();
        sim
    }

    // ---- inspection ----

    /// Every transaction so far, including refused ones.
    pub fn transactions(&self) -> &[Transaction] {
        &self.log
    }

    /// Return and clear the transaction log.
    pub fn take_transactions(&mut self) -> Vec<Transaction> {
        std::mem::take(&mut self.log)
    }

    /// Every refusal so far, in order.
    pub fn errors(&self) -> &[SimError] {
        &self.errors
    }

    /// The register at `addr` as the chip holds it (not the user buffer). Panics above `12h`.
    pub fn register(&self, addr: u8) -> u8 {
        self.regs.r[usize::from(addr)]
    }

    /// Overwrite a register behind the bus, without any check. For planting values a driver
    /// must cope with, such as corrupt BCD. Panics above `12h`.
    pub fn poke(&mut self, addr: u8, value: u8) {
        self.regs.r[usize::from(addr)] = value;
        self.sync_buffer();
    }

    /// The register pointer.
    pub fn pointer(&self) -> u8 {
        self.regs.pointer
    }

    /// INT/SQW is low because an enabled alarm flag is set and INTCN is 1 ("Control Register").
    pub fn interrupt_asserted(&self) -> bool {
        let c = self.regs.r[usize::from(addr::CONTROL)];
        let s = self.regs.r[usize::from(addr::STATUS)];
        c & bit::INTCN != 0
            && ((c & bit::A1IE != 0 && s & bit::A1F != 0)
                || (c & bit::A2IE != 0 && s & bit::A2F != 0))
    }

    /// Square-wave frequency on INT/SQW in hertz, or `None` when INTCN selects interrupts, the
    /// oscillator is stopped, or the chip is on battery with BBSQW clear.
    pub fn square_wave_hz(&self) -> Option<u32> {
        let c = self.regs.r[usize::from(addr::CONTROL)];
        if c & bit::INTCN != 0 || !self.oscillator_running() {
            return None;
        }
        if self.on_battery && c & bit::BBSQW == 0 {
            return None;
        }
        Some(match (c & bit::RS) >> 3 {
            0 => 1,
            1 => 1024,
            2 => 4096,
            _ => 8192,
        })
    }

    /// The 32kHz pin is driving 32.768 kHz: EN32kHz set and the oscillator running.
    pub fn output_32khz(&self) -> bool {
        self.regs.r[usize::from(addr::STATUS)] & bit::EN32KHZ != 0 && self.oscillator_running()
    }

    /// The oscillator is running. It stops when the test calls
    /// [`stop_oscillator`](Self::stop_oscillator), or on battery with EOSC set.
    pub fn oscillator_running(&self) -> bool {
        !self.oscillator_stopped
            && !(self.on_battery && self.regs.r[usize::from(addr::CONTROL)] & bit::EOSC != 0)
    }

    // ---- test controls ----

    /// Temperature the next conversion will measure, in quarter degrees Celsius. The register
    /// format holds -128.00 to +127.75 C, so the value is clamped to -512..=511.
    pub fn set_ambient_quarters(&mut self, quarters: i16) {
        self.ambient_quarters = quarters.clamp(-512, 511);
    }

    /// Conversion time for CONV in milliseconds. Default [`DEFAULT_CONVERSION_MS`].
    pub fn set_conversion_ms(&mut self, ms: u32) {
        self.conversion_ms = ms;
    }

    /// Stop the oscillator, as an external fault would; sets OSF (Status Register, example 4).
    pub fn stop_oscillator(&mut self) {
        self.oscillator_stopped = true;
        self.regs.r[usize::from(addr::STATUS)] |= bit::OSF;
    }

    /// Let the oscillator run again. OSF stays set until the host clears it.
    pub fn start_oscillator(&mut self) {
        self.oscillator_stopped = false;
    }

    /// Switch between VCC and VBAT. On battery with EOSC set the oscillator stops and OSF is set
    /// (Status Register, example 3; Control Register bit 7).
    pub fn set_battery_powered(&mut self, on_battery: bool) {
        self.on_battery = on_battery;
        self.check_eosc();
    }

    fn check_eosc(&mut self) {
        if self.on_battery && self.regs.r[usize::from(addr::CONTROL)] & bit::EOSC != 0 {
            self.regs.r[usize::from(addr::STATUS)] |= bit::OSF;
        }
    }

    /// Advance simulated time. The clock counts only while the oscillator runs; every whole
    /// second it updates the time registers and then tests the alarms.
    pub fn advance_ms(&mut self, ms: u64) {
        let mut left = ms;
        while left > 0 && self.oscillator_running() {
            // Step to the next event: a conversion ending, the 64 s conversion or a new second.
            let mut step = left
                .min(u64::from(1000 - self.sub_ms))
                .min(AUTO_CONVERSION_MS - self.auto_ms);
            if let Some(c) = self.conversion_left {
                step = step.min(u64::from(c));
            }
            left -= step;
            self.sub_ms += step as u32;
            self.auto_ms += step;
            if let Some(c) = self.conversion_left {
                let c = c - step as u32;
                if c == 0 {
                    self.finish_conversion();
                } else {
                    self.conversion_left = Some(c);
                }
            }
            if self.auto_ms >= AUTO_CONVERSION_MS {
                self.auto_ms = 0;
                self.write_temperature();
            }
            if self.sub_ms >= 1000 {
                self.sub_ms = 0;
                self.tick_second();
            }
        }
    }

    /// Advance by whole seconds.
    pub fn advance_secs(&mut self, secs: u64) {
        self.advance_ms(secs * 1000);
    }

    fn write_temperature(&mut self) {
        let q = self.ambient_quarters;
        self.regs.r[usize::from(addr::TEMP_MSB)] = (q >> 2) as i8 as u8;
        self.regs.r[usize::from(addr::TEMP_LSB)] = ((q & 0x3) as u8) << 6;
    }

    fn finish_conversion(&mut self) {
        self.conversion_left = None;
        self.write_temperature();
        self.regs.r[usize::from(addr::CONTROL)] &= !bit::CONV;
        self.regs.r[usize::from(addr::STATUS)] &= !bit::BSY;
    }

    // ---- clock and calendar ----

    fn tick_second(&mut self) {
        let r = &mut self.regs.r;
        let sec = bcd(r[0]) + 1;
        if sec < 60 {
            r[0] = to_bcd(sec);
        } else {
            r[0] = 0;
            let min = bcd(r[1]) + 1;
            if min < 60 {
                r[1] = to_bcd(min);
            } else {
                r[1] = 0;
                let (h24, h12) = decode_hour(r[2]);
                let next = (h24 + 1) % 24;
                r[2] = encode_hour(next, h12);
                if next == 0 {
                    roll_day(r);
                }
            }
        }
        self.sync_buffer();
        self.check_alarms();
    }

    fn check_alarms(&mut self) {
        let r = self.regs.r;
        let (now_h, _) = decode_hour(r[2]);
        let now = Now {
            sec: bcd(r[0]),
            min: bcd(r[1]),
            hour: now_h,
            day: r[3] & 0x07,
            date: bcd(r[4] & 0x3F),
        };
        let a1 = [r[7], r[8], r[9], r[10]];
        let a1_hit = alarm_matches(a1[0], now.sec_eq(a1[0]))
            && alarm_matches(a1[1], now.min == bcd(a1[1] & 0x7F))
            && alarm_matches(a1[2], now.hour_eq(a1[2]))
            && alarm_matches(a1[3], now.day_date_eq(a1[3]));
        if a1_hit {
            self.regs.r[usize::from(addr::STATUS)] |= bit::A1F;
        }
        // Alarm 2 has no seconds register: it is tested at 00 seconds (Table 2).
        let a2 = [r[11], r[12], r[13]];
        let a2_hit = now.sec == 0
            && alarm_matches(a2[0], now.min == bcd(a2[0] & 0x7F))
            && alarm_matches(a2[1], now.hour_eq(a2[1]))
            && alarm_matches(a2[2], now.day_date_eq(a2[2]));
        if a2_hit {
            self.regs.r[usize::from(addr::STATUS)] |= bit::A2F;
        }
    }

    fn sync_buffer(&mut self) {
        self.buffer.copy_from_slice(&self.regs.r[..7]);
    }

    // ---- bus ----

    fn read_byte(&mut self, regs: &mut Regs) -> u8 {
        let p = regs.pointer;
        let v = if p <= addr::YEAR {
            self.buffer[usize::from(p)]
        } else {
            regs.r[usize::from(p)]
        };
        regs.pointer = if p >= LAST { 0 } else { p + 1 };
        if regs.pointer == 0 {
            // The pointer rolled over to zero: refresh the user buffer ("Address Map").
            self.buffer.copy_from_slice(&regs.r[..7]);
        }
        v
    }

    fn write_byte(regs: &mut Regs, value: u8, touched: &mut u32) -> Result<(), SimError> {
        let p = regs.pointer;
        let reg = &REGS[usize::from(p)];
        if reg.read_only {
            return Err(SimError::ReadOnlyRegister { name: reg.name });
        }
        let bad = value & (reg.zero | reg.read_only_bits);
        if bad != 0 {
            return Err(SimError::ReadOnlyBits {
                name: reg.name,
                bits: bad,
            });
        }
        let old = regs.r[usize::from(p)];
        // Clear-only bits: writing 0 clears, writing 1 keeps the old value. For OSF the second
        // half is an assumption (UNVERIFIED against datasheet): page 14 says it only for A2F
        // and A1F.
        let keep = reg.clear_only | reg.read_only_bits;
        let new = (value & !keep) | (old & value & reg.clear_only) | (old & reg.read_only_bits);
        regs.r[usize::from(p)] = new;
        *touched |= 1 << p;
        regs.pointer = if p >= LAST { 0 } else { p + 1 };
        Ok(())
    }

    fn run(&mut self, operations: &mut [Operation<'_>]) -> Result<Commit, SimError> {
        let mut regs = self.regs.clone();
        let mut touched = 0u32;
        let mut prev_write = false;
        let mut seconds_written = false;
        let old_control = regs.r[usize::from(addr::CONTROL)];
        for op in operations.iter_mut() {
            match op {
                Operation::Write(bytes) => {
                    let mut data = &bytes[..];
                    if !prev_write {
                        // First byte after a START or repeated START is the word address.
                        if let Some((&p, rest)) = data.split_first() {
                            if p > LAST {
                                return Err(SimError::BadPointer(p));
                            }
                            regs.pointer = p;
                            data = rest;
                        }
                    }
                    for &b in data {
                        if regs.pointer == addr::SECONDS {
                            seconds_written = true;
                        }
                        Self::write_byte(&mut regs, b, &mut touched)?;
                    }
                    prev_write = !bytes.is_empty() || prev_write;
                }
                Operation::Read(buf) => {
                    if prev_write {
                        // Repeated START: the user buffer is synchronised again. Page 12
                        // ("Clock and Calendar") says the buffers synchronise on a START; that
                        // this includes a repeated START is the simulator's reading
                        // (UNVERIFIED against datasheet).
                        self.buffer.copy_from_slice(&regs.r[..7]);
                    }
                    for b in buf.iter_mut() {
                        *b = self.read_byte(&mut regs);
                    }
                    prev_write = false;
                }
            }
        }
        validate(&regs.r, touched)?;
        let new_control = regs.r[usize::from(addr::CONTROL)];
        let conv_started = new_control & bit::CONV != 0 && touched & (1 << addr::CONTROL) != 0;
        if conv_started && regs.r[usize::from(addr::STATUS)] & bit::BSY != 0 {
            return Err(SimError::ConversionBusy);
        }
        // CONV cannot be cleared by the host while a conversion runs: page 13 ("Control
        // Register (0Eh)", bit 5) says CONV stays 1 until the conversion ends. That a written 0
        // is ignored is the simulator's reading of that passage (UNVERIFIED against datasheet).
        if old_control & bit::CONV != 0 && new_control & bit::CONV == 0 {
            regs.r[usize::from(addr::CONTROL)] |= bit::CONV;
        }
        Ok(Commit {
            regs,
            conv_started,
            seconds_written,
        })
    }
}

struct Commit {
    regs: Regs,
    conv_started: bool,
    seconds_written: bool,
}

impl ErrorType for Ds3231Sim {
    type Error = SimError;
}

impl I2c for Ds3231Sim {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        // START: the user buffer is synchronised to the time registers.
        self.sync_buffer();
        let result = if address == ADDRESS {
            self.run(operations)
        } else {
            Err(SimError::Nack { address })
        };
        let ops = operations
            .iter()
            .map(|op| match op {
                Operation::Write(b) => Op::Write(b.to_vec()),
                Operation::Read(b) => Op::Read(b.to_vec()),
            })
            .collect();
        self.log.push(Transaction { address, ops });
        match result {
            Ok(commit) => {
                self.regs = commit.regs;
                if commit.seconds_written {
                    // Writing the seconds register resets the countdown chain ("Clock and
                    // Calendar", p. 12).
                    self.sub_ms = 0;
                }
                if commit.conv_started && self.conversion_left.is_none() {
                    self.regs.r[usize::from(addr::STATUS)] |= bit::BSY;
                    self.conversion_left = Some(self.conversion_ms.max(1));
                }
                self.check_eosc();
                Ok(())
            }
            Err(e) => {
                self.errors.push(e);
                Err(e)
            }
        }
    }
}

// ---- helpers, independent of the driver crate ----

fn bcd(v: u8) -> u8 {
    (v >> 4) * 10 + (v & 0x0F)
}

fn to_bcd(v: u8) -> u8 {
    ((v / 10) << 4) | (v % 10)
}

fn bcd_ok(v: u8) -> bool {
    v & 0x0F <= 9 && v >> 4 <= 9
}

/// Hour of day 0..=23 and whether the register is in 12-hour mode.
fn decode_hour(reg: u8) -> (u8, bool) {
    if reg & bit::H12 != 0 {
        let h = bcd(reg & 0x1F) % 12;
        let pm = reg & bit::PM != 0;
        (if pm { h + 12 } else { h }, true)
    } else {
        (bcd(reg & 0x3F), false)
    }
}

fn encode_hour(h24: u8, h12: bool) -> u8 {
    if h12 {
        let pm = if h24 >= 12 { bit::PM } else { 0 };
        let h = match h24 % 12 {
            0 => 12,
            h => h,
        };
        bit::H12 | pm | to_bcd(h)
    } else {
        to_bcd(h24)
    }
}

/// Leap years as the simulator models them: two-digit year divisible by 4. The datasheet says
/// only that leap-year compensation is valid up to 2100; this rule is the simulator's reading of
/// that, not a datasheet statement (UNVERIFIED against datasheet).
pub fn is_leap(yy: u8) -> bool {
    yy % 4 == 0
}

/// Days in `month` (1..=12) of two-digit year `yy`, with [`is_leap`] for February.
pub fn days_in_month(month: u8, yy: u8) -> u8 {
    match month {
        2 if is_leap(yy) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn roll_day(r: &mut [u8; REG_COUNT]) {
    // Day of week counts 1..=7 and increments at midnight.
    let dow = r[3] & 0x07;
    r[3] = if dow >= 7 { 1 } else { dow + 1 };
    let year = bcd(r[6]);
    let month = bcd(r[5] & 0x1F);
    let date = bcd(r[4] & 0x3F) + 1;
    if date <= days_in_month(month, year) {
        r[4] = to_bcd(date);
        return;
    }
    r[4] = 0x01;
    let century = r[5] & bit::CENTURY;
    if month < 12 {
        r[5] = century | to_bcd(month + 1);
        return;
    }
    // December to January; the century bit toggles when the year overflows 99 to 00.
    if year < 99 {
        r[5] = century | 0x01;
        r[6] = to_bcd(year + 1);
    } else {
        r[5] = (century ^ bit::CENTURY) | 0x01;
        r[6] = 0x00;
    }
}

struct Now {
    sec: u8,
    min: u8,
    hour: u8,
    day: u8,
    date: u8,
}

impl Now {
    fn sec_eq(&self, reg: u8) -> bool {
        self.sec == bcd(reg & 0x7F)
    }

    /// The alarm hour and the clock hour are compared as hour of day. The datasheet does not say
    /// how an alarm in one hour mode compares with a clock in the other (UNVERIFIED against
    /// datasheet); the driver always writes both in the same mode.
    fn hour_eq(&self, reg: u8) -> bool {
        decode_hour(reg & 0x7F).0 == self.hour
    }

    fn day_date_eq(&self, reg: u8) -> bool {
        if reg & bit::DY_DT != 0 {
            reg & 0x0F == self.day
        } else {
            bcd(reg & 0x3F) == self.date
        }
    }
}

/// A field matches when its mask bit is set or its value equals the clock.
fn alarm_matches(reg: u8, equal: bool) -> bool {
    reg & bit::ALARM_MASK != 0 || equal
}

fn check_range(name: &'static str, v: u8, field: u8, lo: u8, hi: u8) -> Result<(), SimError> {
    if !bcd_ok(field) || !(lo..=hi).contains(&bcd(field)) {
        return Err(SimError::IllegalValue { name, value: v });
    }
    Ok(())
}

fn check_hour(name: &'static str, v: u8) -> Result<(), SimError> {
    if v & bit::H12 != 0 {
        check_range(name, v, v & 0x1F, 1, 12)
    } else {
        check_range(name, v, v & 0x3F, 0, 23)
    }
}

fn check_day_date(name: &'static str, v: u8) -> Result<(), SimError> {
    if v & bit::DY_DT != 0 {
        if v & 0x30 != 0 {
            return Err(SimError::IllegalValue { name, value: v });
        }
        check_range(name, v, v & 0x0F, 1, 7)
    } else {
        check_range(name, v, v & 0x3F, 1, 31)
    }
}

/// Check every register a transaction wrote, after the whole transaction, so that a multi-byte
/// write is judged on its final state.
fn validate(r: &[u8; REG_COUNT], touched: u32) -> Result<(), SimError> {
    let t = |a: u8| touched & (1 << a) != 0;
    let name = |a: u8| REGS[usize::from(a)].name;
    if t(addr::SECONDS) {
        check_range(name(0), r[0], r[0], 0, 59)?;
    }
    if t(addr::MINUTES) {
        check_range(name(1), r[1], r[1], 0, 59)?;
    }
    if t(addr::HOURS) {
        check_hour(name(2), r[2])?;
    }
    if t(addr::DAY) {
        check_range(name(3), r[3], r[3], 1, 7)?;
    }
    if t(addr::DATE) {
        check_range(name(4), r[4], r[4], 1, 31)?;
    }
    if t(addr::MONTH) {
        check_range(name(5), r[5], r[5] & 0x1F, 1, 12)?;
    }
    if t(addr::YEAR) {
        check_range(name(6), r[6], r[6], 0, 99)?;
    }
    if t(addr::DATE) || t(addr::MONTH) || t(addr::YEAR) {
        let (date, month, year) = (bcd(r[4]), bcd(r[5] & 0x1F), bcd(r[6]));
        if date > days_in_month(month, year) {
            return Err(SimError::IllegalDate { date, month, year });
        }
    }
    // Alarm fields are checked only where the mask bit is clear; a masked field is ignored.
    let unmasked = |a: u8| t(a) && r[usize::from(a)] & bit::ALARM_MASK == 0;
    for a in [addr::A1_SECONDS, addr::A1_MINUTES, addr::A2_MINUTES] {
        if unmasked(a) {
            check_range(name(a), r[usize::from(a)], r[usize::from(a)], 0, 59)?;
        }
    }
    for a in [addr::A1_HOURS, addr::A2_HOURS] {
        if unmasked(a) {
            check_hour(name(a), r[usize::from(a)])?;
        }
    }
    for a in [addr::A1_DAY_DATE, addr::A2_DAY_DATE] {
        if unmasked(a) {
            check_day_date(name(a), r[usize::from(a)])?;
        }
    }
    let m = |a: u8| (r[usize::from(a)] >> 7) & 1;
    if (addr::A1_SECONDS..=addr::A1_DAY_DATE).any(t) {
        let masks = m(7) | m(8) << 1 | m(9) << 2 | m(10) << 3;
        // Table 2, alarm 1: 1111, 1110, 1100, 1000, 0000 (A1M4..A1M1).
        if !matches!(masks, 0b1111 | 0b1110 | 0b1100 | 0b1000 | 0b0000) {
            return Err(SimError::IllegalAlarmMask {
                alarm: Alarm::One,
                masks,
            });
        }
    }
    if (addr::A2_MINUTES..=addr::A2_DAY_DATE).any(t) {
        let masks = m(11) | m(12) << 1 | m(13) << 2;
        // Table 2, alarm 2: 111, 110, 100, 000 (A2M4..A2M2).
        if !matches!(masks, 0b111 | 0b110 | 0b100 | 0b000) {
            return Err(SimError::IllegalAlarmMask {
                alarm: Alarm::Two,
                masks,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
