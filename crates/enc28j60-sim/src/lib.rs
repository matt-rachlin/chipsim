//! Register-level simulator of the Microchip ENC28J60, for testing drivers on the host.
//!
//! [`Enc28j60Sim`] implements `embedded-hal` 1.0 [`SpiDevice`]. Each `transaction` is one
//! chip-select frame. The simulator decodes the seven SPI commands of DS39662E Table 4-1
//! (RCR, RBM, WCR, WBM, BFS, BFC, SRC) byte by byte and models:
//!
//! - the four register banks and the five common registers (section 3.1, Tables 3-1 and 3-2),
//!   with reset values and per-bit write rules;
//! - the 8 KiB buffer with the read pointer wrapping at ERXND and both pointers wrapping at
//!   `1FFFh` (sections 3.2, 4.2.2 and 4.2.4);
//! - the PHY registers behind the MII interface (section 3.3, Table 3-3), link status with the
//!   latching PHSTAT1.LLSTAT bit and the link change interrupt (section 12.1.5);
//! - transmit: on ECON1.TXRTS the frame between ETXST and ETXND is captured and a transmit
//!   status vector is written at ETXND + 1 (section 7.1, Table 7-1);
//! - receive: [`Enc28j60Sim::inject_frame`] writes the six-byte header and the frame with CRC
//!   into the circular FIFO, pads to an even address, and updates EPKTCNT and EIR.PKTIF
//!   (section 7.2, Table 7-3); ERXRDPT is buffered low byte first (section 7.2.4).
//!
//! It is stricter than the chip. Operations the datasheet forbids, or that the chip silently
//! ignores but that indicate a driver bug, return a [`SimError`] instead of being ignored: see
//! that type for the list. Every transaction is recorded with its MOSI and MISO bytes so tests
//! can assert on the exact bus traffic.
//!
//! Three silicon errata (DS80349C) can be switched on as faults through [`Errata`] in
//! [`SimConfig`], so a driver that leaves out the work around fails a behaviour test: issue 12
//! (a transmit abort stalls the transmit logic until ECON1.TXRST is pulsed), issue 13 (a late
//! collision abort can leave ECON1.TXRTS set with EIR.TXIF clear) and issue 14 (an even value
//! in ERXRDPT corrupts the receive buffer). The errata describe the symptoms, not the
//! mechanism; how the simulator produces each symptom is its own choice and is stated on each
//! field of [`Errata`]. All three are off by default.
//!
//! Not modelled: DMA, built-in self-test, MII scan, power save, the receive filters other than
//! the CRC check, timing, and collisions other than the ones a test asks for with
//! [`Enc28j60Sim::late_collisions`]. The simulator has not been compared with a real chip.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{ErrorKind, ErrorType, Operation, SpiDevice};

pub mod regmap;

use regmap::Slot;

/// Size of the buffer memory (section 3.2).
pub const BUFFER_SIZE: usize = 0x2000;
const ADDR_MASK: u16 = 0x1FFF;
const TSV_LEN: u16 = 7;
const CRC_LEN: usize = 4;

/// An operation the simulator refused. The SPI transaction that caused it returns this error
/// and is still recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimError {
    /// First byte of a frame is not one of the seven commands of Table 4-1.
    UnknownCommand(u8),
    /// Address `1Ah` was read or written; section 3.1 forbids any access.
    NoAccessAddress {
        /// Bank selected at the time.
        bank: u8,
    },
    /// WCR, BFS or BFC to an address that is unimplemented or reserved (Table 3-1). The chip
    /// ignores such writes; the simulator treats them as a driver bug.
    WriteToUnimplemented {
        /// Bank selected at the time.
        bank: u8,
        /// 5-bit address.
        addr: u8,
    },
    /// Write to a register with no writable or clearable bits.
    ReadOnlyRegister {
        /// Register name.
        name: &'static str,
    },
    /// A write would set bits that are read-only, reserved or unimplemented.
    ReadOnlyBits {
        /// Register name.
        name: &'static str,
        /// Offending bits.
        bits: u8,
    },
    /// BFS or BFC on a MAC or MII register (sections 4.2.5 and 4.2.6).
    BitFieldOnNonEth {
        /// Register name.
        name: &'static str,
    },
    /// More bytes clocked after a command than it takes (WCR, BFS, BFC, RCR, SRC).
    ExtraBytes {
        /// Command byte of the frame.
        command: u8,
    },
    /// Chip select rose before WCR, BFS or BFC received its data byte.
    IncompleteCommand {
        /// Command byte of the frame.
        command: u8,
    },
    /// ERXST or ERXND written while ECON1.RXEN is set (section 3.2.1).
    ReceiveBufferChangedWhileEnabled,
    /// ECON1.TXRTS set while ECON1.TXRST holds the transmit logic in reset.
    TransmitWhileInReset,
    /// ETXST..ETXND plus the status vector is empty, runs past `1FFFh` or overlaps the
    /// receive buffer (section 3.2.2).
    TransmitRange {
        /// ETXST.
        start: u16,
        /// ETXND.
        end: u16,
    },
    /// MII write or read started while MISTAT.BUSY is set (sections 3.3.1 and 3.3.2).
    MiiBusy,
    /// MII write to a read-only PHY register (Table 3-3).
    PhyReadOnly {
        /// PHY address.
        addr: u8,
    },
    /// MII access to an unimplemented PHY address (section 3.3).
    PhyUnimplemented {
        /// PHY address.
        addr: u8,
    },
    /// A feature the simulator does not model.
    Unsupported(&'static str),
}

impl core::fmt::Display for SimError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SimError {}

impl embedded_hal::spi::Error for SimError {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

/// One chip-select frame as seen on the bus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transaction {
    /// Bytes the host sent.
    pub mosi: Vec<u8>,
    /// Bytes the simulator returned, one per MOSI byte.
    pub miso: Vec<u8>,
}

/// A frame captured when the host set ECON1.TXRTS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxFrame {
    /// Per-packet control byte at ETXST (Figure 7-1).
    pub control: u8,
    /// Frame bytes from ETXST + 1 to ETXND, as written by the host (no padding or CRC).
    pub data: Vec<u8>,
}

/// Result of [`Enc28j60Sim::inject_frame`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inject {
    /// Written into the receive FIFO.
    Accepted,
    /// ECON1.RXEN or MACON1.MARXEN is clear, or ECON1.RXRST is set.
    ReceiveDisabled,
    /// ERXFCON.CRCEN is set and the CRC was wrong (section 8.0).
    FilteredBadCrc,
    /// Longer than MAMXFL and MACON3.HFRMEN is clear.
    TooLong,
    /// Not enough free FIFO space (section 7.2.4); EIR.RXERIF set.
    NoSpace,
    /// EPKTCNT is 255 (section 7.2.4); EIR.RXERIF set.
    CountFull,
}

/// Simulator settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimConfig {
    /// EREVID value. Default `06h`, the value Table 1 of the silicon errata (DS80349C) gives
    /// for revision B7. The datasheet itself does not list revision values.
    pub revision: u8,
    /// Link state at power-on.
    pub link_up: bool,
    /// ESTAT reads that return CLKRDY = 0 after power-on, to model the oscillator start-up
    /// timer (section 2.2). Default 0.
    pub clkrdy_after_reads: u32,
    /// MISTAT reads that return BUSY = 1 after each MII operation. Default 0.
    pub mii_busy_reads: u32,
    /// Silicon errata to model as faults. Default: none.
    pub errata: Errata,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            revision: 0x06,
            link_up: true,
            clkrdy_after_reads: 0,
            mii_busy_reads: 0,
            errata: Errata::default(),
        }
    }
}

/// Silicon errata the simulator can model, each off by default. Issue numbers are those of the
/// ENC28J60 Silicon Errata and Data Sheet Clarification, Microchip DS80349C, which lists all
/// three as affecting revisions B1, B4, B5 and B7.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Errata {
    /// Issue 12, "Transmit Logic": after a transmit abort the next transmit request may never
    /// complete. Modelled as: after any abort, a rising ECON1.TXRTS leaves TXRTS set and sets
    /// neither EIR.TXIF nor EIR.TXERIF, until the host sets ECON1.TXRST. The errata says the
    /// stall "may" happen; the simulator makes it happen every time.
    pub tx_stall_after_abort: bool,
    /// Issue 13, "PHY": a late collision abort can fail to reset the transmit state machine,
    /// leaving ECON1.TXRTS set and EIR.TXIF clear while EIR.TXERIF and the late collision bit
    /// of the status vector are set. Modelled as: every abort leaves TXRTS set and TXIF clear.
    /// The errata says this happens "in some cases"; the simulator makes it happen every time.
    pub abort_leaves_txrts_set: bool,
    /// Issue 14, "Memory (Ethernet Buffer)": an even value in ERXRDPT may corrupt the receive
    /// buffer, including the next packet pointer and the receive status vector. Modelled as:
    /// after ERXRDPT is written with an even value, the next packet the simulator writes into
    /// the FIFO gets bit 0 of its next packet pointer flipped and its status vector zeroed. The
    /// errata does not say what the corruption looks like; this shape is the simulator's
    /// choice, picked so that a driver checking the header can see it.
    pub even_erxrdpt_corrupts: bool,
}

#[derive(Clone, Copy, Debug)]
enum State {
    Command,
    Rcr {
        addr: u8,
        dummy_sent: bool,
        done: bool,
    },
    Rbm,
    Wcr {
        addr: u8,
        done: bool,
    },
    Wbm,
    Bfs {
        addr: u8,
        done: bool,
    },
    Bfc {
        addr: u8,
        done: bool,
    },
    Src,
}

/// The simulated chip.
pub struct Enc28j60Sim {
    config: SimConfig,
    banks: [[u8; 27]; 4],
    common: [u8; 5],
    buffer: Box<[u8; BUFFER_SIZE]>,
    phy: [u16; 32],
    erxrdptl_latch: u8,
    hw_write_ptr: u16,
    link_up: bool,
    clkrdy_countdown: u32,
    mii_busy_countdown: u32,
    fail_next_tx: bool,
    late_collisions: u32,
    stall_next_tx: bool,
    tx_stalled: bool,
    rx_corrupt_armed: bool,
    tx_attempts: u32,
    transactions: Vec<Transaction>,
    transmitted: Vec<TxFrame>,
    errors: Vec<SimError>,
}

impl Default for Enc28j60Sim {
    fn default() -> Self {
        Self::new()
    }
}

impl Enc28j60Sim {
    /// A chip just after power-on with the default [`SimConfig`].
    pub fn new() -> Self {
        Self::with_config(SimConfig::default())
    }

    /// A chip just after power-on.
    pub fn with_config(config: SimConfig) -> Self {
        let mut sim = Self {
            config,
            banks: [[0; 27]; 4],
            common: [0; 5],
            buffer: Box::new([0; BUFFER_SIZE]),
            phy: [0; 32],
            erxrdptl_latch: 0,
            hw_write_ptr: 0,
            link_up: config.link_up,
            clkrdy_countdown: config.clkrdy_after_reads,
            mii_busy_countdown: 0,
            fail_next_tx: false,
            late_collisions: 0,
            stall_next_tx: false,
            tx_stalled: false,
            rx_corrupt_armed: false,
            tx_attempts: 0,
            transactions: Vec::new(),
            transmitted: Vec::new(),
            errors: Vec::new(),
        };
        sim.system_reset();
        // CLKRDY is 0 at POR (Table 3-2 note 1) and sets when the start-up timer expires.
        if sim.clkrdy_countdown == 0 {
            sim.common[2] |= 0x01;
        }
        sim
    }

    /// System reset (section 11.2): every register to its reset value, the buffer kept,
    /// ESTAT.CLKRDY kept.
    fn system_reset(&mut self) {
        let clkrdy = self.common[2] & 0x01;
        for (b, bank) in self.banks.iter_mut().enumerate() {
            for (a, v) in bank.iter_mut().enumerate() {
                *v = match regmap::BANKS[b][a] {
                    Slot::Reg { reset, .. } => reset,
                    _ => 0,
                };
            }
        }
        for (i, v) in self.common.iter_mut().enumerate() {
            *v = match regmap::COMMON[i] {
                Slot::Reg { reset, .. } => reset,
                _ => 0,
            };
        }
        self.common[2] |= clkrdy;
        self.banks[3][usize::from(regmap::EREVID)] = self.config.revision & 0x1F;
        self.erxrdptl_latch = self.banks[0][usize::from(regmap::ERXRDPTL)];
        self.hw_write_ptr = self.reg16(0, regmap::ERXSTL);
        self.mii_busy_countdown = 0;
        // Section 11.3: a System Reset includes a Transmit Only Reset.
        self.tx_stalled = false;
        self.phy_reset();
    }

    /// PHY registers to their reset values (Table 3-3). PDPXMD resets to 0 here (half duplex),
    /// as if LEDB were wired for half duplex (section 2.6).
    fn phy_reset(&mut self) {
        self.phy = [0; 32];
        self.phy[usize::from(regmap::PHSTAT1)] = 0x1800;
        self.phy[usize::from(regmap::PHID1)] = 0x0083;
        self.phy[usize::from(regmap::PHID2)] = 0x1400;
        self.phy[usize::from(regmap::PHLCON)] = 0x3422;
        self.update_phstat2();
    }

    fn update_phstat2(&mut self) {
        let mut v = 0;
        if self.link_up {
            v |= 1 << 10;
        }
        if self.phy[usize::from(regmap::PHCON1)] & (1 << 8) != 0 {
            v |= 1 << 9;
        }
        self.phy[usize::from(regmap::PHSTAT2)] = v;
    }

    // ---- inspection for tests ----

    /// Every transaction since creation or the last [`take_transactions`](Self::take_transactions).
    pub fn transactions(&self) -> &[Transaction] {
        &self.transactions
    }

    /// Return and forget the recorded transactions.
    pub fn take_transactions(&mut self) -> Vec<Transaction> {
        std::mem::take(&mut self.transactions)
    }

    /// The MOSI bytes of each recorded transaction.
    pub fn mosi_log(&self) -> Vec<Vec<u8>> {
        self.transactions.iter().map(|t| t.mosi.clone()).collect()
    }

    /// Every error returned so far.
    pub fn errors(&self) -> &[SimError] {
        &self.errors
    }

    /// Frames transmitted so far.
    pub fn transmitted(&self) -> &[TxFrame] {
        &self.transmitted
    }

    /// Return and forget the transmitted frames.
    pub fn take_transmitted(&mut self) -> Vec<TxFrame> {
        std::mem::take(&mut self.transmitted)
    }

    /// The bank ECON1.BSEL selects.
    pub fn bank(&self) -> u8 {
        self.common[4] & 0x03
    }

    /// Number of times ECON1.TXRTS has risen, including attempts that aborted or stalled.
    pub fn transmit_attempts(&self) -> u32 {
        self.tx_attempts
    }

    /// True while the transmit logic is stalled ([`Errata::tx_stall_after_abort`] or
    /// [`stall_next_transmit`](Self::stall_next_transmit)); only ECON1.TXRST clears it.
    pub fn transmit_stalled(&self) -> bool {
        self.tx_stalled
    }

    /// Raw value of a control register, without read side effects. `addr >= 1Bh` reads a
    /// common register whatever `bank` is.
    pub fn register(&self, bank: u8, addr: u8) -> u8 {
        if addr >= 0x1B {
            self.common[usize::from(addr - 0x1B)]
        } else {
            self.banks[usize::from(bank & 3)][usize::from(addr)]
        }
    }

    /// Raw value of a PHY register, without read side effects.
    pub fn phy_register(&self, addr: u8) -> u16 {
        self.phy[usize::from(addr & 0x1F)]
    }

    /// The buffer memory.
    pub fn buffer(&self) -> &[u8] {
        &self.buffer[..]
    }

    /// The buffer memory, writable, so a test can corrupt what the driver will read.
    pub fn buffer_mut(&mut self) -> &mut [u8] {
        &mut self.buffer[..]
    }

    /// True when the INT pin would be driven low: ESTAT.INT and EIE.INTIE (section 12.1).
    pub fn interrupt_asserted(&self) -> bool {
        self.int_pending() && self.common[0] & 0x80 != 0
    }

    // ---- stimulus for tests ----

    /// Change the link state. On a change PHIR.PLNKIF sets; with PHIE.PLNKIE and PHIE.PGEIE
    /// set, PHIR.PGIF and EIR.LINKIF set too (section 12.1.5). Link down latches
    /// PHSTAT1.LLSTAT low (Register 3-5).
    pub fn set_link(&mut self, up: bool) {
        if up == self.link_up {
            return;
        }
        self.link_up = up;
        self.update_phstat2();
        if !up {
            self.phy[usize::from(regmap::PHSTAT1)] &= !(1 << 2);
        }
        self.phy[usize::from(regmap::PHIR)] |= 1 << 4;
        let phie = self.phy[usize::from(regmap::PHIE)];
        if phie & (1 << 4) != 0 && phie & (1 << 1) != 0 {
            self.phy[usize::from(regmap::PHIR)] |= 1 << 2;
            self.common[1] |= 1 << 4;
        }
    }

    /// Make the next transmission abort: ESTAT.TXABRT and EIR.TXERIF set, status vector
    /// without the done bit.
    pub fn fail_next_transmit(&mut self) {
        self.fail_next_tx = true;
    }

    /// Make each of the next `n` transmit attempts abort with a late collision: status vector
    /// bit 29 set and bit 23 clear, ESTAT.TXABRT and EIR.TXERIF set (DS80349C issue 13).
    /// ESTAT.LATECOL is left clear, which issue 15 says can happen.
    pub fn late_collisions(&mut self, n: u32) {
        self.late_collisions = n;
    }

    /// Make the next transmit request hang: ECON1.TXRTS stays set and neither EIR.TXIF nor
    /// EIR.TXERIF sets, until the host sets ECON1.TXRST. This is a stimulus for a driver's
    /// timeout path, not a chip behaviour the datasheet or errata describe.
    pub fn stall_next_transmit(&mut self) {
        self.stall_next_tx = true;
    }

    /// Receive `frame` (destination address to end of payload). The simulator appends a
    /// valid CRC.
    pub fn inject_frame(&mut self, frame: &[u8]) -> Inject {
        let mut with_crc = frame.to_vec();
        with_crc.extend_from_slice(&crc32(frame).to_le_bytes());
        self.inject_frame_with_crc(&with_crc)
    }

    /// Receive `frame`, whose last four bytes are taken as the CRC as sent on the wire.
    pub fn inject_frame_with_crc(&mut self, frame: &[u8]) -> Inject {
        let econ1 = self.common[4];
        let macon1 = self.banks[2][usize::from(regmap::MACON1)];
        if econ1 & 0x04 == 0 || econ1 & 0x40 != 0 || macon1 & 0x01 == 0 {
            return Inject::ReceiveDisabled;
        }
        let crc_ok = frame.len() >= CRC_LEN && {
            let (body, fcs) = frame.split_at(frame.len() - CRC_LEN);
            crc32(body).to_le_bytes() == fcs
        };
        if !crc_ok && self.banks[1][usize::from(regmap::ERXFCON)] & 0x20 != 0 {
            return Inject::FilteredBadCrc;
        }
        let max = self.reg16(2, regmap::MAMXFLL);
        let huge = self.banks[2][usize::from(regmap::MACON3)] & 0x04 != 0;
        if frame.len() > usize::from(max) && !huge {
            return Inject::TooLong;
        }
        let count = self.banks[1][usize::from(regmap::EPKTCNT)];
        if count == 255 {
            self.common[1] |= 0x01;
            return Inject::CountFull;
        }

        let st = self.reg16(0, regmap::ERXSTL);
        let nd = self.reg16(0, regmap::ERXNDL);
        let size = usize::from(nd) - usize::from(st) + 1;
        let used = 6 + frame.len();
        let padded = used + (used % 2);
        if padded >= size || padded > self.rx_free_space() {
            self.common[1] |= 0x01;
            return Inject::NoSpace;
        }
        let wr = self.hw_write_ptr;
        let next = self.rx_advance(wr, padded);

        let byte_count = u16::try_from(frame.len()).unwrap_or(u16::MAX);
        let mut status = self.rx_status(frame, crc_ok);
        let mut next_field = next;
        if self.rx_corrupt_armed {
            // Errata issue 14, as modelled (see `Errata::even_erxrdpt_corrupts`).
            self.rx_corrupt_armed = false;
            next_field ^= 0x0001;
            status = 0;
        }
        let mut header = Vec::with_capacity(6);
        header.extend_from_slice(&next_field.to_le_bytes());
        header.extend_from_slice(&byte_count.to_le_bytes());
        header.extend_from_slice(&status.to_le_bytes());
        let mut p = wr;
        for &b in header.iter().chain(frame) {
            self.buffer[usize::from(p)] = b;
            p = self.rx_advance(p, 1);
        }
        self.hw_write_ptr = next;
        let [lo, hi] = next.to_le_bytes();
        self.banks[0][usize::from(regmap::ERXWRPTL)] = lo;
        self.banks[0][usize::from(regmap::ERXWRPTL) + 1] = hi;
        self.banks[1][usize::from(regmap::EPKTCNT)] = count + 1;
        self.common[1] |= 0x40;
        Inject::Accepted
    }

    /// Receive status bits 31-16 (Table 7-3).
    fn rx_status(&self, frame: &[u8], crc_ok: bool) -> u16 {
        let mut s = 0u16;
        if crc_ok {
            s |= 1 << (23 - 16);
        } else {
            s |= 1 << (20 - 16);
        }
        if frame.len() >= 6 {
            if frame[..6].iter().all(|&b| b == 0xFF) {
                s |= 1 << (25 - 16);
            } else if frame[0] & 1 != 0 {
                s |= 1 << (24 - 16);
            }
        }
        s
    }

    /// Free receive space, DS39662E Example 7-2.
    fn rx_free_space(&self) -> usize {
        let st = usize::from(self.reg16(0, regmap::ERXSTL));
        let nd = usize::from(self.reg16(0, regmap::ERXNDL));
        let wr = usize::from(self.hw_write_ptr);
        let rd = usize::from(self.reg16(0, regmap::ERXRDPTL));
        match wr.cmp(&rd) {
            std::cmp::Ordering::Greater => (nd - st) - (wr - rd),
            std::cmp::Ordering::Equal => nd - st,
            std::cmp::Ordering::Less => rd - wr - 1,
        }
    }

    /// Advance `addr` by `n` inside the circular receive FIFO (section 3.2.1).
    fn rx_advance(&self, addr: u16, n: usize) -> u16 {
        let st = usize::from(self.reg16(0, regmap::ERXSTL));
        let nd = usize::from(self.reg16(0, regmap::ERXNDL));
        let size = nd - st + 1;
        let off = (usize::from(addr) - st + n) % size;
        u16::try_from(st + off).unwrap_or(0)
    }

    // ---- register helpers ----

    fn reg16(&self, bank: usize, low: u8) -> u16 {
        let lo = self.banks[bank][usize::from(low)];
        let hi = self.banks[bank][usize::from(low) + 1];
        u16::from_le_bytes([lo, hi]) & ADDR_MASK
    }

    fn set_reg16(&mut self, bank: usize, low: u8, value: u16) {
        let [lo, hi] = (value & ADDR_MASK).to_le_bytes();
        self.banks[bank][usize::from(low)] = lo;
        self.banks[bank][usize::from(low) + 1] = hi;
    }

    fn int_pending(&self) -> bool {
        self.common[1] & self.common[0] & 0x7B != 0
    }

    fn slot_or_err(&self, addr: u8) -> Result<Slot, SimError> {
        let bank = self.bank();
        let slot = regmap::slot(bank, addr);
        if slot == Slot::NoAccess {
            return Err(SimError::NoAccessAddress { bank });
        }
        Ok(slot)
    }

    /// RCR of one byte, with read side effects.
    fn read_control(&mut self, addr: u8) -> Result<u8, SimError> {
        let slot = self.slot_or_err(addr)?;
        if !matches!(slot, Slot::Reg { .. }) {
            // Unimplemented and reserved addresses read as zero (section 3.1).
            return Ok(0);
        }
        let bank = self.bank();
        match (bank, addr) {
            (_, regmap::ESTAT) => {
                if self.clkrdy_countdown > 0 {
                    self.clkrdy_countdown -= 1;
                    if self.clkrdy_countdown == 0 {
                        self.common[2] |= 0x01;
                    }
                    return Ok((self.common[2] & !0x81) | self.int_bit());
                }
                Ok((self.common[2] & !0x80) | self.int_bit())
            }
            (3, regmap::MISTAT) => {
                if self.mii_busy_countdown > 0 {
                    self.mii_busy_countdown -= 1;
                    return Ok(0x01);
                }
                Ok(0x00)
            }
            _ => Ok(self.register(bank, addr)),
        }
    }

    fn int_bit(&self) -> u8 {
        if self.int_pending() { 0x80 } else { 0 }
    }

    /// Apply a host write (WCR, BFS or BFC) with the per-bit rules, then its side effects.
    fn write_control(&mut self, addr: u8, op: WriteOp, data: u8) -> Result<(), SimError> {
        let slot = self.slot_or_err(addr)?;
        let bank = self.bank();
        let Slot::Reg {
            name,
            group,
            writable,
            clearable,
            ..
        } = slot
        else {
            return Err(SimError::WriteToUnimplemented { bank, addr });
        };
        if writable == 0 && clearable == 0 {
            return Err(SimError::ReadOnlyRegister { name });
        }
        if op != WriteOp::Wcr && group != regmap::Group::Eth {
            return Err(SimError::BitFieldOnNonEth { name });
        }
        let old = self.register(bank, addr);
        let new = match op {
            WriteOp::Wcr => {
                // A 1 may only go to writable bits; a 0 clears writable and clearable bits.
                let bad = data & !writable;
                if bad != 0 {
                    return Err(SimError::ReadOnlyBits { name, bits: bad });
                }
                (old & !(writable | clearable)) | data
            }
            WriteOp::Bfs => {
                let bad = data & !writable;
                if bad != 0 {
                    return Err(SimError::ReadOnlyBits { name, bits: bad });
                }
                old | data
            }
            WriteOp::Bfc => {
                let bad = data & !(writable | clearable);
                if bad != 0 {
                    return Err(SimError::ReadOnlyBits { name, bits: bad });
                }
                old & !data
            }
        };
        self.commit(bank, addr, old, new)
    }

    fn commit(&mut self, bank: u8, addr: u8, old: u8, new: u8) -> Result<(), SimError> {
        let rxen = self.common[4] & 0x04 != 0;
        match (bank, addr) {
            (_, regmap::ECON1) => {
                if new & 0x20 != 0 {
                    return Err(SimError::Unsupported("DMA (ECON1.DMAST)"));
                }
                let mut new = new;
                // Section 11.3: TXRST aborts a pending transmission. It also ends a stall
                // (DS80349C issue 12 work around).
                if new & 0x80 != 0 {
                    new &= !0x08;
                    self.tx_stalled = false;
                }
                // Section 11.4: RXRST clears RXEN.
                if new & 0x40 != 0 {
                    new &= !0x04;
                }
                let start_tx = old & 0x08 == 0 && new & 0x08 != 0;
                if start_tx && new & 0x80 != 0 {
                    return Err(SimError::TransmitWhileInReset);
                }
                self.common[4] = new;
                if start_tx {
                    self.transmit()?;
                }
                Ok(())
            }
            (_, regmap::ECON2) => {
                // PKTDEC is self-clearing (Register 3-2 note 1); section 7.2.4.
                if new & 0x40 != 0 {
                    let c = &mut self.banks[1][usize::from(regmap::EPKTCNT)];
                    *c = c.saturating_sub(1);
                    if *c == 0 {
                        self.common[1] &= !0x40;
                    }
                }
                self.common[3] = new & !0x40;
                Ok(())
            }
            (0, regmap::ERXSTL | regmap::ERXSTH | regmap::ERXNDL | regmap::ERXNDH) => {
                if rxen {
                    return Err(SimError::ReceiveBufferChangedWhileEnabled);
                }
                self.banks[0][usize::from(addr)] = new;
                // Section 6.1: the internal write pointer follows ERXST.
                self.hw_write_ptr = self.reg16(0, regmap::ERXSTL);
                Ok(())
            }
            (0, regmap::ERXRDPTL) => {
                // Section 7.2.4: buffered until the high byte is written.
                self.erxrdptl_latch = new;
                Ok(())
            }
            (0, regmap::ERXRDPTH) => {
                self.banks[0][usize::from(regmap::ERXRDPTL)] = self.erxrdptl_latch;
                self.banks[0][usize::from(regmap::ERXRDPTH)] = new;
                if self.config.errata.even_erxrdpt_corrupts && self.erxrdptl_latch & 1 == 0 {
                    self.rx_corrupt_armed = true;
                }
                Ok(())
            }
            (2, regmap::MICMD) => {
                if new & 0x02 != 0 {
                    return Err(SimError::Unsupported("MII scan (MICMD.MIISCAN)"));
                }
                if old & 0x01 == 0 && new & 0x01 != 0 {
                    if self.mii_busy_countdown > 0 {
                        return Err(SimError::MiiBusy);
                    }
                    let reg = self.banks[2][usize::from(regmap::MIREGADR)];
                    let v = self.phy_read(reg)?;
                    let [lo, hi] = v.to_le_bytes();
                    self.banks[2][usize::from(regmap::MIRDL)] = lo;
                    self.banks[2][usize::from(regmap::MIRDH)] = hi;
                    self.mii_busy_countdown = self.config.mii_busy_reads;
                }
                self.banks[2][usize::from(addr)] = new;
                Ok(())
            }
            (2, regmap::MIWRH) => {
                if self.mii_busy_countdown > 0 {
                    return Err(SimError::MiiBusy);
                }
                self.banks[2][usize::from(addr)] = new;
                let reg = self.banks[2][usize::from(regmap::MIREGADR)];
                let lo = self.banks[2][usize::from(regmap::MIWRL)];
                self.phy_write(reg, u16::from_le_bytes([lo, new]))?;
                self.mii_busy_countdown = self.config.mii_busy_reads;
                Ok(())
            }
            _ => {
                if addr >= 0x1B {
                    self.common[usize::from(addr - 0x1B)] = new;
                } else {
                    self.banks[usize::from(bank)][usize::from(addr)] = new;
                }
                Ok(())
            }
        }
    }

    // ---- PHY (section 3.3) ----

    fn phy_read(&mut self, addr: u8) -> Result<u16, SimError> {
        let addr = addr & 0x1F;
        match addr {
            regmap::PHSTAT1 => {
                let v = self.phy[usize::from(addr)];
                // LLSTAT re-arms to the current link state after a read (Register 3-5).
                let idx = usize::from(addr);
                if self.link_up {
                    self.phy[idx] |= 1 << 2;
                } else {
                    self.phy[idx] &= !(1 << 2);
                }
                Ok(v)
            }
            regmap::PHIR => {
                // Reading PHIR clears PLNKIF, PGIF and EIR.LINKIF (section 12.1.5).
                let v = self.phy[usize::from(addr)];
                self.phy[usize::from(addr)] &= !((1 << 4) | (1 << 2));
                self.common[1] &= !(1 << 4);
                Ok(v)
            }
            regmap::PHCON1
            | regmap::PHID1
            | regmap::PHID2
            | regmap::PHCON2
            | regmap::PHSTAT2
            | regmap::PHIE
            | regmap::PHLCON => Ok(self.phy[usize::from(addr)]),
            _ => Err(SimError::PhyUnimplemented { addr }),
        }
    }

    fn phy_write(&mut self, addr: u8, value: u16) -> Result<(), SimError> {
        let addr = addr & 0x1F;
        match addr {
            regmap::PHSTAT1 | regmap::PHID1 | regmap::PHID2 | regmap::PHSTAT2 | regmap::PHIR => {
                Err(SimError::PhyReadOnly { addr })
            }
            regmap::PHCON1 => {
                if value & (1 << 15) != 0 {
                    // PRST: reset the PHY; PRST clears itself (section 11.5).
                    self.phy_reset();
                    return Ok(());
                }
                self.phy[usize::from(addr)] = value & 0x4900;
                self.update_phstat2();
                Ok(())
            }
            regmap::PHCON2 => {
                self.phy[usize::from(addr)] = value & 0x6500;
                Ok(())
            }
            regmap::PHIE => {
                self.phy[usize::from(addr)] = value & 0x0012;
                Ok(())
            }
            regmap::PHLCON => {
                self.phy[usize::from(addr)] = value;
                Ok(())
            }
            _ => Err(SimError::PhyUnimplemented { addr }),
        }
    }

    // ---- transmit (section 7.1) ----

    fn transmit(&mut self) -> Result<(), SimError> {
        let start = self.reg16(0, regmap::ETXSTL);
        let end = self.reg16(0, regmap::ETXNDL);
        let rx_st = self.reg16(0, regmap::ERXSTL);
        let rx_nd = self.reg16(0, regmap::ERXNDL);
        let last = u32::from(end) + u32::from(TSV_LEN);
        let overlaps = u32::from(start) <= u32::from(rx_nd) && u32::from(rx_st) <= last;
        if start >= end || last > u32::from(ADDR_MASK) || overlaps {
            self.common[4] &= !0x08;
            return Err(SimError::TransmitRange { start, end });
        }
        let control = self.buffer[usize::from(start)];
        let data = self.buffer[usize::from(start) + 1..=usize::from(end)].to_vec();
        self.tx_attempts += 1;

        if self.stall_next_tx || self.tx_stalled {
            // TXRTS stays set and no flag sets: the request never completes.
            self.stall_next_tx = false;
            self.tx_stalled = true;
            return Ok(());
        }

        let mut tsv = [0u8; TSV_LEN as usize];
        let late = self.late_collisions > 0;
        let aborted = self.fail_next_tx || late;
        if late {
            self.late_collisions -= 1;
            tsv[3] |= 0x20; // bit 29, late collision
        }
        if aborted {
            self.fail_next_tx = false;
            self.common[2] |= 0x02; // ESTAT.TXABRT
            self.common[1] |= 0x02; // EIR.TXERIF
            if self.config.errata.tx_stall_after_abort {
                self.tx_stalled = true;
            }
        } else {
            let count = u16::try_from(self.wire_length(control, &data)).unwrap_or(u16::MAX);
            tsv[0..2].copy_from_slice(&count.to_le_bytes());
            tsv[2] = 0x80; // bit 23, done
            if data.len() >= 6 {
                if data[..6].iter().all(|&b| b == 0xFF) {
                    tsv[3] |= 0x02; // bit 25, broadcast
                } else if data[0] & 1 != 0 {
                    tsv[3] |= 0x01; // bit 24, multicast
                }
            }
            // Simplification: no collisions, so bytes on the wire equal the byte count.
            tsv[4..6].copy_from_slice(&count.to_le_bytes());
            self.transmitted.push(TxFrame { control, data });
        }
        for (i, b) in tsv.iter().enumerate() {
            self.buffer[usize::from(end) + 1 + i] = *b;
        }
        if aborted && self.config.errata.abort_leaves_txrts_set {
            // Errata issue 13, as modelled: TXRTS stays set and TXIF stays clear.
            return Ok(());
        }
        self.common[4] &= !0x08; // TXRTS clears
        self.common[1] |= 0x08; // EIR.TXIF
        Ok(())
    }

    /// Frame length after padding and CRC, from MACON3 (Register 6-2) or the per-packet
    /// control byte (Figure 7-1).
    fn wire_length(&self, control: u8, data: &[u8]) -> usize {
        let macon3 = self.banks[2][usize::from(regmap::MACON3)];
        let (pad_to, crc) = if control & 0x01 != 0 {
            (
                if control & 0x04 != 0 { 60 } else { 0 },
                control & 0x02 != 0,
            )
        } else {
            let vlan = data.len() >= 14 && data[12] == 0x81 && data[13] == 0x00;
            let pad = match macon3 >> 5 {
                0b001 => 60,
                0b011 | 0b111 => 64,
                0b101 if vlan => 64,
                0b101 => 60,
                _ => 0,
            };
            (pad, macon3 & 0x10 != 0)
        };
        data.len().max(pad_to) + if crc { CRC_LEN } else { 0 }
    }

    // ---- buffer memory (sections 4.2.2 and 4.2.4) ----

    fn rbm(&mut self) -> u8 {
        let p = self.reg16(0, regmap::ERDPTL);
        let v = self.buffer[usize::from(p)];
        if self.common[3] & 0x80 != 0 {
            let nd = self.reg16(0, regmap::ERXNDL);
            let next = if p == nd {
                self.reg16(0, regmap::ERXSTL)
            } else {
                (p + 1) & ADDR_MASK
            };
            self.set_reg16(0, regmap::ERDPTL, next);
        }
        v
    }

    fn wbm(&mut self, v: u8) {
        let p = self.reg16(0, regmap::EWRPTL);
        self.buffer[usize::from(p)] = v;
        if self.common[3] & 0x80 != 0 {
            self.set_reg16(0, regmap::EWRPTL, (p + 1) & ADDR_MASK);
        }
    }

    // ---- SPI byte engine (section 4.2) ----

    fn exchange(&mut self, state: &mut State, mosi: u8, command: u8) -> Result<u8, SimError> {
        match *state {
            State::Command => {
                let arg = mosi & 0x1F;
                *state = match mosi >> 5 {
                    0b000 => {
                        self.slot_or_err(arg)?;
                        State::Rcr {
                            addr: arg,
                            dummy_sent: false,
                            done: false,
                        }
                    }
                    0b001 if arg == 0x1A => State::Rbm,
                    0b010 => State::Wcr {
                        addr: arg,
                        done: false,
                    },
                    0b011 if arg == 0x1A => State::Wbm,
                    0b100 => State::Bfs {
                        addr: arg,
                        done: false,
                    },
                    0b101 => State::Bfc {
                        addr: arg,
                        done: false,
                    },
                    0b111 if arg == 0x1F => {
                        self.system_reset();
                        State::Src
                    }
                    _ => return Err(SimError::UnknownCommand(mosi)),
                };
                Ok(0)
            }
            State::Rcr {
                addr,
                dummy_sent,
                done,
            } => {
                if done {
                    return Err(SimError::ExtraBytes { command });
                }
                let needs_dummy = matches!(
                    regmap::slot(self.bank(), addr),
                    Slot::Reg {
                        group: regmap::Group::Mac | regmap::Group::Mii,
                        ..
                    }
                );
                if needs_dummy && !dummy_sent {
                    *state = State::Rcr {
                        addr,
                        dummy_sent: true,
                        done: false,
                    };
                    // Section 4.2.1: MAC and MII registers shift out a dummy byte first.
                    return Ok(0);
                }
                *state = State::Rcr {
                    addr,
                    dummy_sent,
                    done: true,
                };
                self.read_control(addr)
            }
            State::Rbm => Ok(self.rbm()),
            State::Wbm => {
                self.wbm(mosi);
                Ok(0)
            }
            State::Wcr { addr, done } | State::Bfs { addr, done } | State::Bfc { addr, done } => {
                if done {
                    return Err(SimError::ExtraBytes { command });
                }
                let op = match *state {
                    State::Wcr { .. } => WriteOp::Wcr,
                    State::Bfs { .. } => WriteOp::Bfs,
                    _ => WriteOp::Bfc,
                };
                *state = match op {
                    WriteOp::Wcr => State::Wcr { addr, done: true },
                    WriteOp::Bfs => State::Bfs { addr, done: true },
                    WriteOp::Bfc => State::Bfc { addr, done: true },
                };
                self.write_control(addr, op, mosi)?;
                Ok(0)
            }
            State::Src => Err(SimError::ExtraBytes { command }),
        }
    }

    fn run(&mut self, ops: &mut [Operation<'_, u8>], t: &mut Transaction) -> Result<(), SimError> {
        let mut state = State::Command;
        let mut command = 0u8;
        let mut step = |sim: &mut Self, b: u8, t: &mut Transaction| -> Result<u8, SimError> {
            if t.mosi.is_empty() {
                command = b;
            }
            t.mosi.push(b);
            match sim.exchange(&mut state, b, command) {
                Ok(o) => {
                    t.miso.push(o);
                    Ok(o)
                }
                Err(e) => {
                    t.miso.push(0);
                    Err(e)
                }
            }
        };
        for op in ops.iter_mut() {
            match op {
                Operation::Write(w) => {
                    for &b in w.iter() {
                        step(self, b, t)?;
                    }
                }
                Operation::Read(r) => {
                    for x in r.iter_mut() {
                        *x = step(self, 0, t)?;
                    }
                }
                Operation::Transfer(r, w) => {
                    for i in 0..r.len().max(w.len()) {
                        let o = step(self, w.get(i).copied().unwrap_or(0), t)?;
                        if let Some(x) = r.get_mut(i) {
                            *x = o;
                        }
                    }
                }
                Operation::TransferInPlace(buf) => {
                    for x in buf.iter_mut() {
                        *x = step(self, *x, t)?;
                    }
                }
                Operation::DelayNs(_) => {}
            }
        }
        // Chip select rises.
        match state {
            State::Wcr { done: false, .. }
            | State::Bfs { done: false, .. }
            | State::Bfc { done: false, .. } => {
                let command = t.mosi.first().copied().unwrap_or(0);
                Err(SimError::IncompleteCommand { command })
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteOp {
    Wcr,
    Bfs,
    Bfc,
}

impl ErrorType for Enc28j60Sim {
    type Error = SimError;
}

impl SpiDevice for Enc28j60Sim {
    fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), SimError> {
        let mut t = Transaction::default();
        let result = self.run(operations, &mut t);
        self.transactions.push(t);
        if let Err(e) = result {
            self.errors.push(e);
        }
        result
    }
}

/// IEEE 802.3 CRC-32 (reflected polynomial `EDB88320h`), as the MAC appends it. The result
/// goes on the wire least significant byte first, so `crc32(x).to_le_bytes()` is the FCS.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// A [`DelayNs`] that returns at once. The simulator has no notion of time.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopDelay;

impl DelayNs for NoopDelay {
    fn delay_ns(&mut self, _ns: u32) {}
}

/// A [`DelayNs`] that adds up the requested delays, so tests can check the driver waits.
#[derive(Clone, Copy, Debug, Default)]
pub struct CountingDelay {
    /// Total nanoseconds requested.
    pub total_ns: u64,
}

impl DelayNs for CountingDelay {
    fn delay_ns(&mut self, ns: u32) {
        self.total_ns += u64::from(ns);
    }
}

#[cfg(test)]
mod tests;
