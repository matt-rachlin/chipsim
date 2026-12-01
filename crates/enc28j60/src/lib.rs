//! `no_std` driver for the Microchip ENC28J60 10Base-T Ethernet controller over SPI.
//!
//! The driver is written against `embedded-hal` 1.0 [`SpiDevice`] and [`DelayNs`] and follows
//! the datasheet, Microchip DS39662E. Section numbers in the documentation refer to that
//! document. Where the driver follows the separate silicon errata instead, the item cites the
//! issue number in the ENC28J60 Silicon Errata and Data Sheet Clarification, Microchip
//! DS80349C, which lists every issue cited here as affecting revisions B1, B4, B5 and B7.
//!
//! Testing: the driver has been exercised only against the `enc28j60-sim` simulator in this
//! repository, never against a real chip.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)
//!
//! # Buffer layout
//!
//! The 8 KiB buffer (section 3.2) is split into a receive FIFO from [`RX_START`] to [`RX_END`]
//! and a transmit area from [`TX_START`] to the end of memory. The transmit area holds one frame
//! of up to [`MAX_FRAME_LEN`] bytes plus its control byte and the 7-byte transmit status vector.
//!
//! # Example
//!
//! ```
//! use enc28j60::{Config, Enc28j60};
//! use enc28j60_sim::{Enc28j60Sim, NoopDelay};
//!
//! // Fictional, locally administered MAC address.
//! let mac = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
//! let mut eth = Enc28j60::new(Enc28j60Sim::new());
//! eth.init(&mut NoopDelay, &Config::new(mac)).unwrap();
//!
//! let frame = [0xFFu8; 60];
//! let status = eth.send(&frame).unwrap();
//! assert!(status.done());
//! assert_eq!(eth.spi_mut().take_transmitted()[0].data, frame);
//! ```

#![no_std]

use core::fmt;

use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{Operation, SpiDevice};

pub mod regs;

use regs::bits::*;
use regs::{Bank, Group, PhyRegister, Register, opcode};

/// Size of the on-chip buffer memory in bytes (section 3.2).
pub const BUFFER_SIZE: u16 = 0x2000;
/// First byte of the receive FIFO. Even, as section 6.1 recommends, and `0000h`, as the work
/// around for errata issue 5 (DS80349C, "Receive buffer must start at 0000h") requires.
pub const RX_START: u16 = 0x0000;
/// Last byte of the receive FIFO, inclusive (section 3.2.1). Odd, so that the ERXRDPT errata
/// workaround below always writes an odd value.
pub const RX_END: u16 = 0x19FF;
/// First byte of the transmit area: the per-packet control byte goes here (section 7.1).
pub const TX_START: u16 = 0x1A00;
/// Largest frame accepted by [`Enc28j60::send`], without the 4-byte CRC the MAC appends.
pub const MAX_FRAME_LEN: usize = 1514;
/// Maximum frame length programmed into MAMXFL, including CRC (section 6.5 step 4).
pub const MAX_FRAME_LEN_WITH_CRC: u16 = 1518;

const CRC_LEN: usize = 4;
const TSV_LEN: usize = 7;
const RX_HEADER_LEN: usize = 6;
/// Reads of EIR while waiting for TXIF or TXERIF after a transmit request. [`Enc28j60::send`]
/// takes no delay, so this bound counts SPI reads, not time: each read is one RCR frame of two
/// bytes, so the wait lasts at least 100 000 x 16 SPI clocks (about 0.2 s at 8 MHz) plus the
/// host's per-transaction overhead.
pub const TX_POLL_LIMIT: u32 = 100_000;
/// Late collision retries after the first attempt: the bound of the retry loop in errata
/// issue 13 Example 1 (DS80349C), whose counter runs from 0 to 15.
pub const LATE_COLLISION_RETRIES: u32 = 16;
/// ESTAT polls after a reset, each followed by a 10 us delay: at least 10 ms in all.
const CLKRDY_POLL_LIMIT: u32 = 1_000;
/// MISTAT polls during a PHY access, each followed by a 1 us delay: at least 1 ms in all.
const MII_POLL_LIMIT: u32 = 1_000;

/// What the driver was waiting for when it gave up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Wait {
    /// ESTAT.CLKRDY after reset (section 6.4).
    ClockReady,
    /// MISTAT.BUSY during a PHY access (section 3.3).
    MiiBusy,
    /// EIR.TXIF or EIR.TXERIF after a transmit request (section 7.1, errata issue 13).
    TransmitDone,
}

/// Driver error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Error<E> {
    /// The SPI bus returned an error. With the simulator this carries the simulator's
    /// rejection of an illegal operation.
    Spi(E),
    /// A status bit did not change within the poll limit. For [`Wait::ClockReady`] and
    /// [`Wait::MiiBusy`] the limit is a time (the driver delays between polls); for
    /// [`Wait::TransmitDone`] it is [`TX_POLL_LIMIT`] register reads.
    Timeout(Wait),
    /// A frame to send was empty or longer than [`MAX_FRAME_LEN`].
    InvalidFrameLength(usize),
    /// The caller's receive buffer is smaller than the packet. The packet has been dropped and
    /// its buffer space freed.
    BufferTooSmall {
        /// Length of the dropped packet without CRC.
        needed: usize,
    },
    /// The chip set ESTAT.TXABRT (section 7.1). The transmit status vector says why.
    TransmitAborted(TxStatus),
    /// The receive header pointed outside the receive buffer or at an odd address
    /// (section 7.2.2 says packets always start on an even address).
    CorruptReceiveHeader {
        /// The next-packet pointer that was read.
        next_packet: u16,
    },
    /// BFS and BFC work on ETH registers only (sections 4.2.5 and 4.2.6).
    NotEthRegister(Register),
}

impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spi(e) => write!(f, "SPI error: {e:?}"),
            Error::Timeout(w) => write!(f, "timed out waiting for {w:?}"),
            Error::InvalidFrameLength(n) => write!(f, "invalid frame length {n}"),
            Error::BufferTooSmall { needed } => {
                write!(f, "receive buffer too small, need {needed}")
            }
            Error::TransmitAborted(_) => write!(f, "transmission aborted"),
            Error::CorruptReceiveHeader { next_packet } => {
                write!(f, "corrupt receive header, next packet {next_packet:#06x}")
            }
            Error::NotEthRegister(r) => write!(f, "bit field op on non-ETH register {r:?}"),
        }
    }
}

impl<E: fmt::Debug> core::error::Error for Error<E> {}

/// Initialisation settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Config {
    /// MAC address, first byte on the wire first.
    pub mac: [u8; 6],
    /// Full duplex (MACON3.FULDPX and PHCON1.PDPXMD, sections 6.5 and 6.6). Default half.
    pub full_duplex: bool,
    /// Value for ERXFCON (section 8.0). Default: unicast, CRC check and broadcast, which is
    /// also the chip's reset value (Table 3-2).
    pub rx_filter: u8,
}

impl Config {
    /// Half duplex with the reset-default receive filter.
    pub const fn new(mac: [u8; 6]) -> Self {
        Self {
            mac,
            full_duplex: false,
            rx_filter: ERXFCON_UCEN | ERXFCON_CRCEN | ERXFCON_BCEN,
        }
    }
}

/// Interrupt flags and enables. EIE and EIR share bit positions (Registers 12-2 and 12-3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Interrupts(pub u8);

impl Interrupts {
    /// Receive packet pending (PKTIF). Cleared by decrementing EPKTCNT to zero.
    ///
    /// Do not trust this flag to tell whether a packet is waiting: errata issue 6 (DS80349C,
    /// "Receive Packet Pending Interrupt Flag (PKTIF) unreliable") says it does not reliably
    /// report pending packets. Read EPKTCNT with [`Enc28j60::pending_packets`] instead, as
    /// [`Enc28j60::receive`] does. The errata notes that the INT pin still works when the
    /// interrupt is enabled.
    pub const PACKET: Self = Self(INT_PKT);
    /// DMA done (DMAIF).
    pub const DMA: Self = Self(INT_DMA);
    /// Link change (LINKIF). Cleared by reading PHIR, see [`Enc28j60::clear_link_change`].
    pub const LINK: Self = Self(INT_LINK);
    /// Transmit done (TXIF).
    pub const TX: Self = Self(INT_TX);
    /// Transmit error (TXERIF).
    pub const TX_ERROR: Self = Self(INT_TXER);
    /// Receive error (RXERIF): a packet was dropped for lack of space or count.
    pub const RX_ERROR: Self = Self(INT_RXER);
    /// The flags the host can clear with BFC (R/C bits of Register 12-3).
    pub const CLEARABLE: Self = Self(INT_DMA | INT_TX | INT_TXER | INT_RXER);

    /// No flags.
    pub const fn empty() -> Self {
        Self(0)
    }
    /// True if every flag in `other` is set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    /// Union of two sets.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl core::ops::BitOr for Interrupts {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

/// The 7-byte transmit status vector the chip writes after the frame (section 7.1, Table 7-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TxStatus(pub [u8; TSV_LEN]);

impl TxStatus {
    fn bit(&self, n: usize) -> bool {
        self.0[n / 8] & (1 << (n % 8)) != 0
    }
    /// Bits 15-0: bytes in the frame, not counting collided attempts.
    pub fn byte_count(&self) -> u16 {
        u16::from_le_bytes([self.0[0], self.0[1]])
    }
    /// Bits 19-16: collisions during this packet.
    pub fn collision_count(&self) -> u8 {
        self.0[2] & 0x0F
    }
    /// Bit 20: CRC error.
    pub fn crc_error(&self) -> bool {
        self.bit(20)
    }
    /// Bit 21: length check error.
    pub fn length_check_error(&self) -> bool {
        self.bit(21)
    }
    /// Bit 22: length out of range.
    pub fn length_out_of_range(&self) -> bool {
        self.bit(22)
    }
    /// Bit 23: transmission completed.
    pub fn done(&self) -> bool {
        self.bit(23)
    }
    /// Bit 24: multicast destination.
    pub fn multicast(&self) -> bool {
        self.bit(24)
    }
    /// Bit 25: broadcast destination.
    pub fn broadcast(&self) -> bool {
        self.bit(25)
    }
    /// Bit 28: excessive collisions.
    pub fn excessive_collision(&self) -> bool {
        self.bit(28)
    }
    /// Bit 29: late collision.
    pub fn late_collision(&self) -> bool {
        self.bit(29)
    }
    /// Bit 30: giant frame, longer than MAMXFL.
    pub fn giant(&self) -> bool {
        self.bit(30)
    }
    /// Bits 47-32: total bytes on the wire including collided attempts.
    pub fn total_bytes_on_wire(&self) -> u16 {
        u16::from_le_bytes([self.0[4], self.0[5]])
    }
}

/// Status bits 31-16 of the receive status vector (section 7.2.2, Table 7-3), shifted down so
/// that datasheet bit `n` is bit `n - 16` here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct RxStatus(pub u16);

impl RxStatus {
    fn bit(self, n: u32) -> bool {
        self.0 & (1 << (n - 16)) != 0
    }
    /// Bit 16: long event or dropped packet since the last receive.
    pub fn long_or_drop_event(self) -> bool {
        self.bit(16)
    }
    /// Bit 18: carrier event previously seen.
    pub fn carrier_event(self) -> bool {
        self.bit(18)
    }
    /// Bit 20: CRC error.
    pub fn crc_error(self) -> bool {
        self.bit(20)
    }
    /// Bit 21: length check error.
    pub fn length_check_error(self) -> bool {
        self.bit(21)
    }
    /// Bit 22: length out of range.
    pub fn length_out_of_range(self) -> bool {
        self.bit(22)
    }
    /// Bit 23: received OK (valid CRC, no symbol errors).
    pub fn received_ok(self) -> bool {
        self.bit(23)
    }
    /// Bit 24: multicast destination.
    pub fn multicast(self) -> bool {
        self.bit(24)
    }
    /// Bit 25: broadcast destination.
    pub fn broadcast(self) -> bool {
        self.bit(25)
    }
    /// Bit 26: dribble nibble.
    pub fn dribble_nibble(self) -> bool {
        self.bit(26)
    }
    /// Bit 27: control frame.
    pub fn control_frame(self) -> bool {
        self.bit(27)
    }
    /// Bit 28: pause control frame.
    pub fn pause_control_frame(self) -> bool {
        self.bit(28)
    }
    /// Bit 29: unknown control opcode.
    pub fn unknown_opcode(self) -> bool {
        self.bit(29)
    }
    /// Bit 30: VLAN tagged frame.
    pub fn vlan(self) -> bool {
        self.bit(30)
    }
}

/// A packet copied out of the receive buffer by [`Enc28j60::receive`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Received {
    /// Frame length written into the caller's buffer, without the 4-byte CRC.
    pub len: usize,
    /// Receive status vector bits 31-16.
    pub status: RxStatus,
}

/// ENC28J60 driver.
pub struct Enc28j60<SPI> {
    spi: SPI,
    /// Bank selected in ECON1, if known.
    bank: Option<Bank>,
    /// Address of the next unread packet in the receive FIFO.
    next_packet: u16,
}

type Res<T, SPI> = Result<T, Error<<SPI as embedded_hal::spi::ErrorType>::Error>>;

impl<SPI: SpiDevice> Enc28j60<SPI> {
    /// Wrap an SPI device. Call [`init`](Self::init) before sending or receiving.
    pub fn new(spi: SPI) -> Self {
        Self {
            spi,
            bank: None,
            next_packet: RX_START,
        }
    }

    /// Give the SPI device back.
    pub fn release(self) -> SPI {
        self.spi
    }

    /// Borrow the SPI device.
    pub fn spi(&self) -> &SPI {
        &self.spi
    }

    /// Borrow the SPI device mutably. Changing ECON1.BSEL behind the driver's back makes its
    /// cached bank wrong; call [`forget_bank`](Self::forget_bank) after doing so.
    pub fn spi_mut(&mut self) -> &mut SPI {
        &mut self.spi
    }

    /// Forget the cached bank so the next banked access selects it again.
    pub fn forget_bank(&mut self) {
        self.bank = None;
    }

    // ---- raw SPI commands (section 4.2) ----

    fn op_read(&mut self, reg: Register) -> Res<u8, SPI> {
        // MAC and MII registers shift out a dummy byte first (section 4.2.1, Figure 4-4).
        let mut buf = [opcode::RCR | reg.addr, 0, 0];
        let n = if reg.has_dummy_byte() { 3 } else { 2 };
        self.spi
            .transfer_in_place(&mut buf[..n])
            .map_err(Error::Spi)?;
        Ok(buf[n - 1])
    }

    fn op_write(&mut self, op: u8, addr: u8, data: u8) -> Res<(), SPI> {
        self.spi.write(&[op | addr, data]).map_err(Error::Spi)
    }

    /// Select `bank` with BFC then BFS on ECON1.BSEL, unless it is already selected.
    fn select(&mut self, reg: Register) -> Res<(), SPI> {
        let Some(bank) = reg.bank else {
            return Ok(());
        };
        if self.bank == Some(bank) {
            return Ok(());
        }
        self.op_write(opcode::BFC, regs::ECON1.addr, ECON1_BSEL)?;
        if bank as u8 != 0 {
            self.op_write(opcode::BFS, regs::ECON1.addr, bank as u8)?;
        }
        self.bank = Some(bank);
        Ok(())
    }

    // ---- control registers ----

    /// Read a control register, switching bank first if needed (RCR, section 4.2.1).
    pub fn read_reg(&mut self, reg: Register) -> Res<u8, SPI> {
        self.select(reg)?;
        self.op_read(reg)
    }

    /// Write a control register, switching bank first if needed (WCR, section 4.2.3).
    ///
    /// Writing ECON1 this way also writes BSEL; the driver then forgets its cached bank.
    pub fn write_reg(&mut self, reg: Register, value: u8) -> Res<(), SPI> {
        self.select(reg)?;
        self.op_write(opcode::WCR, reg.addr, value)?;
        if reg == regs::ECON1 {
            self.bank = None;
        }
        Ok(())
    }

    /// Set bits in an ETH register (BFS, section 4.2.5).
    pub fn bit_set(&mut self, reg: Register, mask: u8) -> Res<(), SPI> {
        if reg.group != Group::Eth {
            return Err(Error::NotEthRegister(reg));
        }
        self.select(reg)?;
        self.op_write(opcode::BFS, reg.addr, mask)
    }

    /// Clear bits in an ETH register (BFC, section 4.2.6).
    pub fn bit_clear(&mut self, reg: Register, mask: u8) -> Res<(), SPI> {
        if reg.group != Group::Eth {
            return Err(Error::NotEthRegister(reg));
        }
        self.select(reg)?;
        self.op_write(opcode::BFC, reg.addr, mask)
    }

    /// Read a 16-bit register pair given its low register: low byte, then high byte.
    pub fn read_reg16(&mut self, low: Register) -> Res<u16, SPI> {
        let lo = self.read_reg(low)?;
        let hi = self.read_reg(Register {
            addr: low.addr + 1,
            ..low
        })?;
        Ok(u16::from_le_bytes([lo, hi]))
    }

    /// Write a 16-bit register pair given its low register: low byte first, as ERXRDPT
    /// requires (section 7.2.4).
    pub fn write_reg16(&mut self, low: Register, value: u16) -> Res<(), SPI> {
        let [lo, hi] = value.to_le_bytes();
        self.write_reg(low, lo)?;
        self.write_reg(
            Register {
                addr: low.addr + 1,
                ..low
            },
            hi,
        )
    }

    // ---- buffer memory ----

    /// Read `buf.len()` bytes of buffer memory starting at `addr` (RBM, section 4.2.2).
    ///
    /// With ECON2.AUTOINC set, the read pointer wraps from ERXND to ERXST inside the receive
    /// FIFO and from `1FFFh` to `0000h` elsewhere.
    pub fn read_buffer(&mut self, addr: u16, buf: &mut [u8]) -> Res<(), SPI> {
        self.write_reg16(regs::ERDPTL, addr)?;
        self.read_buffer_here(buf)
    }

    fn read_buffer_here(&mut self, buf: &mut [u8]) -> Res<(), SPI> {
        self.spi
            .transaction(&mut [Operation::Write(&[opcode::RBM]), Operation::Read(buf)])
            .map_err(Error::Spi)
    }

    /// Write `data` into buffer memory starting at `addr` (WBM, section 4.2.4).
    pub fn write_buffer(&mut self, addr: u16, data: &[u8]) -> Res<(), SPI> {
        self.write_reg16(regs::EWRPTL, addr)?;
        self.spi
            .transaction(&mut [Operation::Write(&[opcode::WBM]), Operation::Write(data)])
            .map_err(Error::Spi)
    }

    // ---- PHY registers (section 3.3) ----

    fn wait_mii<D: DelayNs>(&mut self, delay: &mut D) -> Res<(), SPI> {
        // The MII operation takes 10.24 us (sections 3.3.1 and 3.3.2).
        delay.delay_ns(10_240);
        for _ in 0..MII_POLL_LIMIT {
            if self.read_reg(regs::MISTAT)? & MISTAT_BUSY == 0 {
                return Ok(());
            }
            delay.delay_us(1);
        }
        Err(Error::Timeout(Wait::MiiBusy))
    }

    /// Read a PHY register through the MII interface (section 3.3.1).
    pub fn read_phy<D: DelayNs>(&mut self, delay: &mut D, reg: PhyRegister) -> Res<u16, SPI> {
        self.write_reg(regs::MIREGADR, reg.0)?;
        self.write_reg(regs::MICMD, MICMD_MIIRD)?;
        self.wait_mii(delay)?;
        self.write_reg(regs::MICMD, 0)?;
        let lo = self.read_reg(regs::MIRDL)?;
        let hi = self.read_reg(regs::MIRDH)?;
        Ok(u16::from_le_bytes([lo, hi]))
    }

    /// Write a PHY register through the MII interface (section 3.3.2). MIWRL first; writing
    /// MIWRH starts the transaction.
    pub fn write_phy<D: DelayNs>(
        &mut self,
        delay: &mut D,
        reg: PhyRegister,
        value: u16,
    ) -> Res<(), SPI> {
        let [lo, hi] = value.to_le_bytes();
        self.write_reg(regs::MIREGADR, reg.0)?;
        self.write_reg(regs::MIWRL, lo)?;
        self.write_reg(regs::MIWRH, hi)?;
        self.wait_mii(delay)
    }

    // ---- reset and init ----

    /// System reset over SPI (SRC, sections 4.2.7 and 11.2), then wait for ESTAT.CLKRDY.
    ///
    /// Waits 1 ms after the command. Section 11.2 asks for at least 50 us before PHY access;
    /// errata issue 2 (DS80349C, "CLKRDY set early") says CLKRDY is not cleared by the reset
    /// command and asks for a wait of at least 1 ms instead of polling.
    pub fn soft_reset<D: DelayNs>(&mut self, delay: &mut D) -> Res<(), SPI> {
        self.spi.write(&[opcode::SRC]).map_err(Error::Spi)?;
        // Reset clears ECON1, so bank 0 is selected (Table 3-2 reset values).
        self.bank = Some(Bank::B0);
        self.next_packet = RX_START;
        delay.delay_ms(1);
        for _ in 0..CLKRDY_POLL_LIMIT {
            if self.read_reg(regs::ESTAT)? & ESTAT_CLKRDY != 0 {
                return Ok(());
            }
            delay.delay_us(10);
        }
        Err(Error::Timeout(Wait::ClockReady))
    }

    /// Reset and initialise the chip, then enable reception (sections 6.0 to 6.6 and 7.2.1).
    pub fn init<D: DelayNs>(&mut self, delay: &mut D, config: &Config) -> Res<(), SPI> {
        self.soft_reset(delay)?;
        // Make the buffer pointer auto-increment explicit; it is also the reset default.
        self.bit_set(regs::ECON2, ECON2_AUTOINC)?;

        // Receive buffer (section 6.1) and transmit buffer (section 6.2).
        self.write_reg16(regs::ERXSTL, RX_START)?;
        self.write_reg16(regs::ERXNDL, RX_END)?;
        self.write_reg16(regs::ERXRDPTL, rx_read_pointer(RX_START))?;
        self.write_reg16(regs::ETXSTL, TX_START)?;
        self.next_packet = RX_START;

        // Receive filters (section 6.3).
        self.write_reg(regs::ERXFCON, config.rx_filter)?;

        // MAC (section 6.5).
        let (macon1, macon3, bbipg) = if config.full_duplex {
            (
                MACON1_MARXEN | MACON1_TXPAUS | MACON1_RXPAUS,
                MACON3_PADCFG0 | MACON3_TXCRCEN | MACON3_FRMLNEN | MACON3_FULDPX,
                0x15,
            )
        } else {
            (
                MACON1_MARXEN,
                MACON3_PADCFG0 | MACON3_TXCRCEN | MACON3_FRMLNEN,
                0x12,
            )
        };
        self.write_reg(regs::MACON1, macon1)?;
        self.write_reg(regs::MACON3, macon3)?;
        self.write_reg(regs::MACON4, MACON4_DEFER)?;
        self.write_reg16(regs::MAMXFLL, MAX_FRAME_LEN_WITH_CRC)?;
        self.write_reg(regs::MABBIPG, bbipg)?;
        self.write_reg(regs::MAIPGL, 0x12)?;
        if !config.full_duplex {
            self.write_reg(regs::MAIPGH, 0x0C)?;
        }
        self.set_mac_address(&config.mac)?;

        // PHY (section 6.6): PDPXMD must match FULDPX; disable half-duplex loopback.
        if config.full_duplex {
            self.write_phy(delay, regs::PHCON1, PHCON1_PDPXMD)?;
        } else {
            self.write_phy(delay, regs::PHCON1, 0)?;
            self.write_phy(delay, regs::PHCON2, PHCON2_HDLDIS)?;
        }

        // Enable reception (section 7.2.1).
        self.bit_set(regs::ECON1, ECON1_RXEN)
    }

    /// Program MAADR1 to MAADR6 (section 6.5 step 9). `mac[0]` is the first byte on the wire.
    pub fn set_mac_address(&mut self, mac: &[u8; 6]) -> Res<(), SPI> {
        let order = [
            regs::MAADR1,
            regs::MAADR2,
            regs::MAADR3,
            regs::MAADR4,
            regs::MAADR5,
            regs::MAADR6,
        ];
        for (reg, byte) in order.into_iter().zip(mac) {
            self.write_reg(reg, *byte)?;
        }
        Ok(())
    }

    /// Read the MAC address back from MAADR1 to MAADR6.
    pub fn mac_address(&mut self) -> Res<[u8; 6], SPI> {
        Ok([
            self.read_reg(regs::MAADR1)?,
            self.read_reg(regs::MAADR2)?,
            self.read_reg(regs::MAADR3)?,
            self.read_reg(regs::MAADR4)?,
            self.read_reg(regs::MAADR5)?,
            self.read_reg(regs::MAADR6)?,
        ])
    }

    /// Silicon revision from EREVID (Table 3-2). The mapping from value to silicon revision is
    /// in the errata, not the datasheet.
    pub fn revision(&mut self) -> Res<u8, SPI> {
        Ok(self.read_reg(regs::EREVID)? & 0x1F)
    }

    // ---- transmit (section 7.1) ----

    /// One transmit attempt of the frame already in the buffer, as errata issue 13 Example 1
    /// (DS80349C) writes it: reset the transmit logic, clear TXIF and TXERIF, set TXRTS, poll
    /// until TXIF or TXERIF sets, then clear TXRTS whatever happened. Returns EIR as last read
    /// and the transmit status vector.
    fn transmit_attempt(&mut self, end: u16) -> Res<(u8, TxStatus), SPI> {
        // Errata issue 12: reset the transmit logic before every request, then clear the flags,
        // since clearing TXRST may itself set TXERIF. Section 11.3: TXRST also clears a TXRTS
        // left set by an earlier stalled attempt.
        self.bit_set(regs::ECON1, ECON1_TXRST)?;
        self.bit_clear(regs::ECON1, ECON1_TXRST)?;
        self.bit_clear(regs::EIR, INT_TX | INT_TXER)?;
        self.bit_set(regs::ECON1, ECON1_TXRTS)?;

        let mut eir = 0;
        let mut finished = false;
        for _ in 0..TX_POLL_LIMIT {
            eir = self.read_reg(regs::EIR)?;
            if eir & (INT_TX | INT_TXER) != 0 {
                finished = true;
                break;
            }
        }
        // Errata issue 13: TXRTS can stay set after an abort; clear it in every case so the
        // transmit state machine is left idle.
        self.bit_clear(regs::ECON1, ECON1_TXRTS)?;
        if !finished {
            return Err(Error::Timeout(Wait::TransmitDone));
        }
        let mut tsv = [0u8; TSV_LEN];
        self.read_buffer(end + 1, &mut tsv)?;
        Ok((eir, TxStatus(tsv)))
    }

    /// Send one Ethernet frame and wait for the chip to finish it.
    ///
    /// `frame` starts at the destination address and ends with the payload; the MAC pads short
    /// frames to 60 bytes and appends the CRC (MACON3 as set by [`init`](Self::init)).
    ///
    /// Sequence: write the per-packet control byte and the frame at [`TX_START`] and set ETXST
    /// and ETXND (section 7.1). Then follow errata issue 13 Example 1 (DS80349C): set and
    /// clear ECON1.TXRST (the issue 12 work around), clear EIR.TXIF and TXERIF, set
    /// ECON1.TXRTS, poll EIR until TXIF or TXERIF sets, clear TXRTS, and read the transmit
    /// status vector from ETXND + 1. If TXERIF is set and the vector reports a late collision,
    /// repeat from the reset, at most [`LATE_COLLISION_RETRIES`] times. Finally check
    /// ESTAT.TXABRT (section 7.1).
    ///
    /// The wait for TXIF or TXERIF is bounded by [`TX_POLL_LIMIT`] reads of EIR, not by time.
    /// On a timeout TXRTS has been cleared, and the next call starts with a transmit reset, so
    /// a stalled transmit does not wedge later sends.
    pub fn send(&mut self, frame: &[u8]) -> Res<TxStatus, SPI> {
        if frame.is_empty() || frame.len() > MAX_FRAME_LEN {
            return Err(Error::InvalidFrameLength(frame.len()));
        }

        // Control byte 00h: use the MACON3 settings (Figure 7-1).
        self.write_reg16(regs::EWRPTL, TX_START)?;
        self.spi
            .transaction(&mut [
                Operation::Write(&[opcode::WBM, 0x00]),
                Operation::Write(frame),
            ])
            .map_err(Error::Spi)?;

        // `frame.len() <= MAX_FRAME_LEN`, so this fits in u16 and stays below 1FFFh.
        let end = TX_START + frame.len() as u16;
        self.write_reg16(regs::ETXSTL, TX_START)?;
        self.write_reg16(regs::ETXNDL, end)?;

        let (mut eir, mut status) = self.transmit_attempt(end)?;
        for _ in 0..LATE_COLLISION_RETRIES {
            if eir & INT_TXER == 0 || !status.late_collision() {
                break;
            }
            // Clear the abort flags of the collided attempt so they describe the retry only
            // (section 12.1.3).
            self.bit_clear(regs::ESTAT, ESTAT_TXABRT | ESTAT_LATECOL)?;
            (eir, status) = self.transmit_attempt(end)?;
        }

        if self.read_reg(regs::ESTAT)? & ESTAT_TXABRT != 0 {
            self.bit_clear(regs::ESTAT, ESTAT_TXABRT | ESTAT_LATECOL)?;
            return Err(Error::TransmitAborted(status));
        }
        Ok(status)
    }

    // ---- receive (section 7.2) ----

    /// Number of packets waiting in the receive buffer (EPKTCNT, section 7.2.4).
    pub fn pending_packets(&mut self) -> Res<u8, SPI> {
        self.read_reg(regs::EPKTCNT)
    }

    /// Copy the next received frame into `buf`, without its CRC, and free its buffer space.
    ///
    /// Returns `Ok(None)` when EPKTCNT is zero. The driver checks EPKTCNT rather than
    /// EIR.PKTIF, the work around for errata issue 6 (DS80349C, "Receive Packet Pending
    /// Interrupt Flag (PKTIF) unreliable").
    ///
    /// Sequence: read the 6-byte header at the next-packet pointer (next pointer, then the
    /// 4-byte receive status vector, section 7.2.2), read the frame (section 7.2.3), move
    /// ERXRDPT (section 7.2.4, with the odd-value errata workaround) and set ECON2.PKTDEC.
    pub fn receive(&mut self, buf: &mut [u8]) -> Res<Option<Received>, SPI> {
        if self.pending_packets()? == 0 {
            return Ok(None);
        }
        let mut header = [0u8; RX_HEADER_LEN];
        self.read_buffer(self.next_packet, &mut header)?;
        let next = u16::from_le_bytes([header[0], header[1]]);
        let byte_count = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let status = RxStatus(u16::from_le_bytes([header[4], header[5]]));
        if !(RX_START..=RX_END).contains(&next) || next % 2 != 0 {
            return Err(Error::CorruptReceiveHeader { next_packet: next });
        }
        let len = byte_count.saturating_sub(CRC_LEN);

        let result = if len > buf.len() {
            Err(Error::BufferTooSmall { needed: len })
        } else {
            // ERDPT already points at the first frame byte (AUTOINC, section 7.2.3).
            self.read_buffer_here(&mut buf[..len])?;
            Ok(Some(Received { len, status }))
        };

        self.next_packet = next;
        self.write_reg16(regs::ERXRDPTL, rx_read_pointer(next))?;
        self.bit_set(regs::ECON2, ECON2_PKTDEC)?;
        result
    }

    // ---- link and interrupts ----

    /// True if the PHY reports link up (PHSTAT2.LSTAT, Register 3-6).
    pub fn link_up<D: DelayNs>(&mut self, delay: &mut D) -> Res<bool, SPI> {
        Ok(self.read_phy(delay, regs::PHSTAT2)? & PHSTAT2_LSTAT != 0)
    }

    /// Read the interrupt flags (EIR, Register 12-3).
    ///
    /// The [`Interrupts::PACKET`] bit in the result is unreliable on every silicon revision
    /// (errata issue 6, DS80349C); use [`pending_packets`](Self::pending_packets) to decide
    /// whether a packet is waiting.
    pub fn interrupt_flags(&mut self) -> Res<Interrupts, SPI> {
        Ok(Interrupts(self.read_reg(regs::EIR)? & 0x7B))
    }

    /// Clear the given flags with BFC on EIR. Only DMA, TX, TX_ERROR and RX_ERROR are
    /// host-clearable (Register 12-3); other bits in `flags` are ignored.
    pub fn clear_interrupt_flags(&mut self, flags: Interrupts) -> Res<(), SPI> {
        let mask = flags.0 & Interrupts::CLEARABLE.0;
        if mask == 0 {
            return Ok(());
        }
        self.bit_clear(regs::EIR, mask)
    }

    /// Write EIE: the sources in `sources` plus INTIE when `global` (Register 12-2).
    pub fn set_interrupt_enable(&mut self, sources: Interrupts, global: bool) -> Res<(), SPI> {
        let intie = if global { EIE_INTIE } else { 0 };
        self.write_reg(regs::EIE, (sources.0 & 0x7B) | intie)
    }

    /// Enable the PHY link change interrupt so EIR.LINKIF can set (PHIE, section 12.1.5).
    pub fn enable_link_change_interrupt<D: DelayNs>(&mut self, delay: &mut D) -> Res<(), SPI> {
        self.write_phy(delay, regs::PHIE, PHIE_PLNKIE | PHIE_PGEIE)
    }

    /// Read PHIR, which clears PLNKIF, PGIF and EIR.LINKIF (section 12.1.5). Returns whether
    /// the link changed since the last read.
    pub fn clear_link_change<D: DelayNs>(&mut self, delay: &mut D) -> Res<bool, SPI> {
        Ok(self.read_phy(delay, regs::PHIR)? & PHIR_PLNKIF != 0)
    }
}

/// ERXRDPT value that frees everything before `next_packet`.
///
/// Section 7.2.4 says to move ERXRDPT to the next packet pointer. Errata issue 14 (DS80349C,
/// "Even values in ERXRDPT may corrupt receive buffer") says to write only odd values, and its
/// Example 2 gives this rule: `next_packet - 1`, or ERXND when the next packet starts at ERXST.
pub const fn rx_read_pointer(next_packet: u16) -> u16 {
    if next_packet == RX_START || next_packet > RX_END {
        RX_END
    } else {
        next_packet - 1
    }
}
