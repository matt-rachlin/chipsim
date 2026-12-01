//! Static description of the 19 registers, written from the DS3231 datasheet (Maxim 19-5170,
//! Rev 10, 3/15): Figure 1 "Timekeeping Registers" for the map and the fixed-zero bits, and the
//! register definitions under "Control Register (0Eh)", "Status Register (0Fh)",
//! "Aging Offset (10h)" and "Temperature Registers (11h–12h)" for power-on values and access.
//!
//! This table is deliberately independent of the driver crate's register constants, so that a
//! wrong address or bit in either place shows up as a test failure rather than agreeing with
//! itself.

/// Number of registers, `00h` to `12h` (Figure 1).
pub const REG_COUNT: usize = 0x13;

/// Last register address. The pointer wraps from here to `00h` ("Address Map").
pub const LAST: u8 = 0x12;

/// Register addresses (Figure 1).
pub mod addr {
    /// Seconds.
    pub const SECONDS: u8 = 0x00;
    /// Minutes.
    pub const MINUTES: u8 = 0x01;
    /// Hours, with the 12/24 bit.
    pub const HOURS: u8 = 0x02;
    /// Day of week, 1 to 7.
    pub const DAY: u8 = 0x03;
    /// Date of month.
    pub const DATE: u8 = 0x04;
    /// Month and century bit.
    pub const MONTH: u8 = 0x05;
    /// Year, 00 to 99.
    pub const YEAR: u8 = 0x06;
    /// Alarm 1 seconds, mask bit A1M1.
    pub const A1_SECONDS: u8 = 0x07;
    /// Alarm 1 minutes, mask bit A1M2.
    pub const A1_MINUTES: u8 = 0x08;
    /// Alarm 1 hours, mask bit A1M3.
    pub const A1_HOURS: u8 = 0x09;
    /// Alarm 1 day or date, mask bit A1M4.
    pub const A1_DAY_DATE: u8 = 0x0A;
    /// Alarm 2 minutes, mask bit A2M2.
    pub const A2_MINUTES: u8 = 0x0B;
    /// Alarm 2 hours, mask bit A2M3.
    pub const A2_HOURS: u8 = 0x0C;
    /// Alarm 2 day or date, mask bit A2M4.
    pub const A2_DAY_DATE: u8 = 0x0D;
    /// Control.
    pub const CONTROL: u8 = 0x0E;
    /// Control/status.
    pub const STATUS: u8 = 0x0F;
    /// Aging offset, two's complement.
    pub const AGING: u8 = 0x10;
    /// Temperature, integer part, two's complement.
    pub const TEMP_MSB: u8 = 0x11;
    /// Temperature, fraction in bits 7 and 6.
    pub const TEMP_LSB: u8 = 0x12;
}

/// Bits used by the simulator's behaviour. Positions from the register definitions.
pub mod bit {
    /// Bit 7 of every alarm register: the mask bit (Table 2).
    pub const ALARM_MASK: u8 = 0x80;
    /// Bit 6 of the alarm day/date registers: day of week when set ("Alarms").
    pub const DY_DT: u8 = 0x40;
    /// Bit 6 of an hours register: 12-hour mode when set ("Clock and Calendar").
    pub const H12: u8 = 0x40;
    /// Bit 5 of an hours register in 12-hour mode: PM when set.
    pub const PM: u8 = 0x20;
    /// Bit 7 of the month register: century.
    pub const CENTURY: u8 = 0x80;
    /// Control bit 7, EOSC (active low enable).
    pub const EOSC: u8 = 0x80;
    /// Control bit 6, BBSQW.
    pub const BBSQW: u8 = 0x40;
    /// Control bit 5, CONV.
    pub const CONV: u8 = 0x20;
    /// Control bits 4 and 3, RS2 and RS1.
    pub const RS: u8 = 0x18;
    /// Control bit 2, INTCN.
    pub const INTCN: u8 = 0x04;
    /// Control bit 1, A2IE.
    pub const A2IE: u8 = 0x02;
    /// Control bit 0, A1IE.
    pub const A1IE: u8 = 0x01;
    /// Status bit 7, OSF.
    pub const OSF: u8 = 0x80;
    /// Status bit 3, EN32kHz.
    pub const EN32KHZ: u8 = 0x08;
    /// Status bit 2, BSY.
    pub const BSY: u8 = 0x04;
    /// Status bit 1, A2F.
    pub const A2F: u8 = 0x02;
    /// Status bit 0, A1F.
    pub const A1F: u8 = 0x01;
}

/// What the host may do with one register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reg {
    /// Datasheet name.
    pub name: &'static str,
    /// Bits shown as `0` in Figure 1. They read 0; writing 1 is refused.
    pub zero: u8,
    /// Bits the host can only clear: writing 0 clears, writing 1 leaves them unchanged
    /// (OSF, A2F, A1F). The datasheet says this of A2F and A1F ("Status Register (0Fh)",
    /// p. 14). For OSF it says only that the bit stays 1 until written 0; that a written 1
    /// leaves OSF unchanged is the simulator's assumption (UNVERIFIED against datasheet).
    pub clear_only: u8,
    /// Bits the host cannot write at all (BSY). Writing 1 is refused.
    pub read_only_bits: u8,
    /// The whole register is read-only (temperature).
    pub read_only: bool,
    /// Value the simulator starts with. For the time and date registers this is the reset
    /// state "01/01/00 01 00:00:00" ("Real-Time Clock", page 10). For control,
    /// status, aging and temperature it is the POR row of each register definition. Figure 1's
    /// note says the alarm registers are undefined at power-on; the simulator uses `00h`, which
    /// is its own choice, not a datasheet value.
    pub reset: u8,
}

const fn rw(name: &'static str, zero: u8, reset: u8) -> Reg {
    Reg {
        name,
        zero,
        clear_only: 0,
        read_only_bits: 0,
        read_only: false,
        reset,
    }
}

/// The register file, indexed by address.
pub const REGS: [Reg; REG_COUNT] = [
    rw("SECONDS", 0x80, 0x00),
    rw("MINUTES", 0x80, 0x00),
    rw("HOURS", 0x80, 0x00),
    rw("DAY", 0xF8, 0x01),
    rw("DATE", 0xC0, 0x01),
    rw("MONTH", 0x60, 0x01),
    rw("YEAR", 0x00, 0x00),
    rw("A1_SECONDS", 0x00, 0x00),
    rw("A1_MINUTES", 0x00, 0x00),
    rw("A1_HOURS", 0x00, 0x00),
    rw("A1_DAY_DATE", 0x00, 0x00),
    rw("A2_MINUTES", 0x00, 0x00),
    rw("A2_HOURS", 0x00, 0x00),
    rw("A2_DAY_DATE", 0x00, 0x00),
    // POR 0001 1100: RS2, RS1 and INTCN set.
    rw("CONTROL", 0x00, 0x1C),
    // POR 1000 1xxx: OSF and EN32kHz set; the simulator starts BSY, A2F and A1F at 0. OSF is
    // treated as clear-only like A2F and A1F (UNVERIFIED against datasheet, see `clear_only`).
    Reg {
        name: "STATUS",
        zero: 0x70,
        clear_only: 0x83,
        read_only_bits: 0x04,
        read_only: false,
        reset: 0x88,
    },
    rw("AGING_OFFSET", 0x00, 0x00),
    Reg {
        name: "TEMP_MSB",
        zero: 0x00,
        clear_only: 0,
        read_only_bits: 0,
        read_only: true,
        reset: 0x00,
    },
    Reg {
        name: "TEMP_LSB",
        zero: 0x3F,
        clear_only: 0,
        read_only_bits: 0,
        read_only: true,
        reset: 0x00,
    },
];
