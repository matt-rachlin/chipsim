//! Register addresses and bit masks.
//!
//! Every address and bit in this module was checked against the DS3231 datasheet, Maxim
//! 19-5170 Rev 10 (3/15): Figure 1 "Timekeeping Registers" (page 11), Table 2 "Alarm Mask Bits"
//! (page 12), "Control Register (0Eh)" (page 13), "Status Register (0Fh)" (page 14), "Aging
//! Offset (10h)" (page 14) and "Temperature Registers (11h–12h)" (page 15).

/// 7-bit I2C address `1101000` (Figures 3 and 4, page 16, and Figure 5, page 17).
pub const ADDRESS: u8 = 0x68;

/// Seconds, BCD 00 to 59.
pub const SECONDS: u8 = 0x00;
/// Minutes, BCD 00 to 59.
pub const MINUTES: u8 = 0x01;
/// Hours with the 12/24 bit.
pub const HOURS: u8 = 0x02;
/// Day of week, 1 to 7.
pub const DAY: u8 = 0x03;
/// Date of month, BCD 01 to 31.
pub const DATE: u8 = 0x04;
/// Month, BCD 01 to 12, and the century bit.
pub const MONTH: u8 = 0x05;
/// Year, BCD 00 to 99.
pub const YEAR: u8 = 0x06;
/// Alarm 1 seconds (A1M1 in bit 7). Alarm 1 occupies `07h` to `0Ah`.
pub const ALARM1: u8 = 0x07;
/// Alarm 2 minutes (A2M2 in bit 7). Alarm 2 occupies `0Bh` to `0Dh`.
pub const ALARM2: u8 = 0x0B;
/// Control register.
pub const CONTROL: u8 = 0x0E;
/// Control/status register.
pub const STATUS: u8 = 0x0F;
/// Aging offset, two's complement.
pub const AGING_OFFSET: u8 = 0x10;
/// Temperature, integer part (MSB), two's complement.
pub const TEMP_MSB: u8 = 0x11;
/// Temperature, fraction in bits 7 and 6 (LSB).
pub const TEMP_LSB: u8 = 0x12;

/// Hours register bit 6: 12-hour mode when set ("Clock and Calendar", page 12).
pub const HOURS_12H: u8 = 1 << 6;
/// Hours register bit 5 in 12-hour mode: PM when set.
pub const HOURS_PM: u8 = 1 << 5;
/// Month register bit 7: century.
pub const MONTH_CENTURY: u8 = 1 << 7;
/// Bit 7 of each alarm register: the mask bit AxMy (Table 2).
pub const ALARM_MASK: u8 = 1 << 7;
/// Bit 6 of the alarm day/date registers: day of week when set, date when clear.
pub const ALARM_DY_DT: u8 = 1 << 6;

/// Control bit 7: EOSC, oscillator stopped on battery when set.
pub const CONTROL_EOSC: u8 = 1 << 7;
/// Control bit 6: BBSQW, battery-backed square wave.
pub const CONTROL_BBSQW: u8 = 1 << 6;
/// Control bit 5: CONV, start a temperature conversion.
pub const CONTROL_CONV: u8 = 1 << 5;
/// Control bit 4: RS2.
pub const CONTROL_RS2: u8 = 1 << 4;
/// Control bit 3: RS1.
pub const CONTROL_RS1: u8 = 1 << 3;
/// Control bit 2: INTCN, alarm interrupts on INT/SQW when set, square wave when clear.
pub const CONTROL_INTCN: u8 = 1 << 2;
/// Control bit 1: A2IE.
pub const CONTROL_A2IE: u8 = 1 << 1;
/// Control bit 0: A1IE.
pub const CONTROL_A1IE: u8 = 1 << 0;

/// Status bit 7: OSF, oscillator stop flag.
pub const STATUS_OSF: u8 = 1 << 7;
/// Status bit 3: EN32kHz.
pub const STATUS_EN32KHZ: u8 = 1 << 3;
/// Status bit 2: BSY, read-only.
pub const STATUS_BSY: u8 = 1 << 2;
/// Status bit 1: A2F.
pub const STATUS_A2F: u8 = 1 << 1;
/// Status bit 0: A1F.
pub const STATUS_A1F: u8 = 1 << 0;
