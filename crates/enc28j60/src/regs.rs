//! Register map, bit masks and SPI opcodes.
//!
//! Every address and bit in this module was checked against the ENC28J60 datasheet,
//! Microchip DS39662E: control register map Table 3-1, register summary Table 3-2, PHY register
//! summary Table 3-3 and the SPI instruction set Table 4-1. Section numbers are given on each
//! item. Values that come from the separate silicon errata and not from the datasheet are marked
//! `UNVERIFIED against datasheet`.

/// SPI command opcodes, DS39662E Table 4-1 (section 4.2).
///
/// The three most significant bits are the opcode and the five least significant bits are the
/// register address argument (RCR, WCR, BFS, BFC) or a fixed constant (RBM, WBM, SRC).
pub mod opcode {
    /// Read Control Register, `000a_aaaa` (section 4.2.1).
    pub const RCR: u8 = 0b000_00000;
    /// Read Buffer Memory, opcode `001` with the constant `1Ah` (section 4.2.2).
    pub const RBM: u8 = 0b001_11010;
    /// Write Control Register, `010a_aaaa` (section 4.2.3).
    pub const WCR: u8 = 0b010_00000;
    /// Write Buffer Memory, opcode `011` with the constant `1Ah` (section 4.2.4).
    pub const WBM: u8 = 0b011_11010;
    /// Bit Field Set, `100a_aaaa`; ETH registers only (section 4.2.5).
    pub const BFS: u8 = 0b100_00000;
    /// Bit Field Clear, `101a_aaaa`; ETH registers only (section 4.2.6).
    pub const BFC: u8 = 0b101_00000;
    /// System Reset Command, opcode `111` with the constant `1Fh` (section 4.2.7).
    pub const SRC: u8 = 0b111_11111;
}

/// One of the four control register banks selected by ECON1.BSEL (section 3.1, Register 3-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Bank {
    /// Bank 0: buffer pointers and DMA.
    B0 = 0,
    /// Bank 1: hash table, pattern match, receive filter, packet count.
    B1 = 1,
    /// Bank 2: MAC and MII registers.
    B2 = 2,
    /// Bank 3: MAC address, self-test, MISTAT, revision, clock out, flow control.
    B3 = 3,
}

/// Register group (section 3.1). The group decides two behaviours on the bus: MAC and MII
/// registers shift out a dummy byte before the data on RCR (section 4.2.1, Figure 4-4), and BFS
/// and BFC work on ETH registers only (sections 4.2.5 and 4.2.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Group {
    /// Names starting with `E`.
    Eth,
    /// Names starting with `MA`.
    Mac,
    /// Names starting with `MI`.
    Mii,
}

/// A control register: its 5-bit address, the bank it lives in (`None` for the five registers
/// at `1Bh` to `1Fh` that appear in every bank) and its group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Register {
    /// 5-bit address within the bank.
    pub addr: u8,
    /// Bank, or `None` for a register common to all banks.
    pub bank: Option<Bank>,
    /// ETH, MAC or MII.
    pub group: Group,
}

impl Register {
    const fn common(addr: u8) -> Self {
        Self {
            addr,
            bank: None,
            group: Group::Eth,
        }
    }
    const fn eth(bank: Bank, addr: u8) -> Self {
        Self {
            addr,
            bank: Some(bank),
            group: Group::Eth,
        }
    }
    const fn mac(bank: Bank, addr: u8) -> Self {
        Self {
            addr,
            bank: Some(bank),
            group: Group::Mac,
        }
    }
    const fn mii(bank: Bank, addr: u8) -> Self {
        Self {
            addr,
            bank: Some(bank),
            group: Group::Mii,
        }
    }
    /// True for MAC and MII registers, which return a dummy byte first on RCR.
    pub const fn has_dummy_byte(self) -> bool {
        !matches!(self.group, Group::Eth)
    }
}

// Common registers, all banks (Table 3-1).
/// Ethernet interrupt enable, `1Bh` (Register 12-2).
pub const EIE: Register = Register::common(0x1B);
/// Ethernet interrupt request flags, `1Ch` (Register 12-3).
pub const EIR: Register = Register::common(0x1C);
/// Ethernet status, `1Dh` (Register 12-1).
pub const ESTAT: Register = Register::common(0x1D);
/// Ethernet control 2, `1Eh` (Register 3-2).
pub const ECON2: Register = Register::common(0x1E);
/// Ethernet control 1, `1Fh` (Register 3-1).
pub const ECON1: Register = Register::common(0x1F);

// Bank 0 (Table 3-1).
/// Buffer read pointer low byte.
pub const ERDPTL: Register = Register::eth(Bank::B0, 0x00);
/// Buffer write pointer low byte.
pub const EWRPTL: Register = Register::eth(Bank::B0, 0x02);
/// Transmit start low byte.
pub const ETXSTL: Register = Register::eth(Bank::B0, 0x04);
/// Transmit end low byte.
pub const ETXNDL: Register = Register::eth(Bank::B0, 0x06);
/// Receive start low byte.
pub const ERXSTL: Register = Register::eth(Bank::B0, 0x08);
/// Receive end low byte.
pub const ERXNDL: Register = Register::eth(Bank::B0, 0x0A);
/// Receive read pointer low byte. Write the low byte first (section 7.2.4).
pub const ERXRDPTL: Register = Register::eth(Bank::B0, 0x0C);
/// Receive hardware write pointer low byte; read-only (section 3.2.1).
pub const ERXWRPTL: Register = Register::eth(Bank::B0, 0x0E);

// Bank 1 (Table 3-1).
/// Receive filter control (section 8.0).
pub const ERXFCON: Register = Register::eth(Bank::B1, 0x18);
/// Ethernet packet count (section 7.2.4).
pub const EPKTCNT: Register = Register::eth(Bank::B1, 0x19);

// Bank 2 (Table 3-1).
/// MAC control 1 (Register 6-1).
pub const MACON1: Register = Register::mac(Bank::B2, 0x00);
/// MAC control 3 (Register 6-2).
pub const MACON3: Register = Register::mac(Bank::B2, 0x02);
/// MAC control 4 (Register 6-3).
pub const MACON4: Register = Register::mac(Bank::B2, 0x03);
/// Back-to-back inter-packet gap (Register 6-4).
pub const MABBIPG: Register = Register::mac(Bank::B2, 0x04);
/// Non-back-to-back inter-packet gap low byte (section 6.5).
pub const MAIPGL: Register = Register::mac(Bank::B2, 0x06);
/// Non-back-to-back inter-packet gap high byte (section 6.5).
pub const MAIPGH: Register = Register::mac(Bank::B2, 0x07);
/// Maximum frame length low byte (section 6.5).
pub const MAMXFLL: Register = Register::mac(Bank::B2, 0x0A);
/// MII command (Register 3-3).
pub const MICMD: Register = Register::mii(Bank::B2, 0x12);
/// MII PHY register address (section 3.3).
pub const MIREGADR: Register = Register::mii(Bank::B2, 0x14);
/// MII write data low byte.
pub const MIWRL: Register = Register::mii(Bank::B2, 0x16);
/// MII write data high byte; writing it starts the PHY write (section 3.3.2).
pub const MIWRH: Register = Register::mii(Bank::B2, 0x17);
/// MII read data low byte.
pub const MIRDL: Register = Register::mii(Bank::B2, 0x18);
/// MII read data high byte.
pub const MIRDH: Register = Register::mii(Bank::B2, 0x19);

// Bank 3 (Table 3-1). The MAC address bytes are not in address order.
/// MAC address byte 5.
pub const MAADR5: Register = Register::mac(Bank::B3, 0x00);
/// MAC address byte 6.
pub const MAADR6: Register = Register::mac(Bank::B3, 0x01);
/// MAC address byte 3.
pub const MAADR3: Register = Register::mac(Bank::B3, 0x02);
/// MAC address byte 4.
pub const MAADR4: Register = Register::mac(Bank::B3, 0x03);
/// MAC address byte 1 (first byte on the wire).
pub const MAADR1: Register = Register::mac(Bank::B3, 0x04);
/// MAC address byte 2.
pub const MAADR2: Register = Register::mac(Bank::B3, 0x05);
/// MII status (Register 3-4).
pub const MISTAT: Register = Register::mii(Bank::B3, 0x0A);
/// Silicon revision ID; read-only (Table 3-2 note 2).
pub const EREVID: Register = Register::eth(Bank::B3, 0x12);

/// Bit masks, named after the datasheet register definitions.
pub mod bits {
    // ECON1, Register 3-1.
    /// ECON1: transmit logic reset.
    pub const ECON1_TXRST: u8 = 1 << 7;
    /// ECON1: receive logic reset.
    pub const ECON1_RXRST: u8 = 1 << 6;
    /// ECON1: DMA start.
    pub const ECON1_DMAST: u8 = 1 << 5;
    /// ECON1: transmit request to send.
    pub const ECON1_TXRTS: u8 = 1 << 3;
    /// ECON1: receive enable.
    pub const ECON1_RXEN: u8 = 1 << 2;
    /// ECON1: bank select field.
    pub const ECON1_BSEL: u8 = 0b11;

    // ECON2, Register 3-2.
    /// ECON2: buffer pointer auto-increment.
    pub const ECON2_AUTOINC: u8 = 1 << 7;
    /// ECON2: decrement EPKTCNT (self-clearing).
    pub const ECON2_PKTDEC: u8 = 1 << 6;

    // ESTAT, Register 12-1.
    /// ESTAT: INT flag (virtual).
    pub const ESTAT_INT: u8 = 1 << 7;
    /// ESTAT: buffer error.
    pub const ESTAT_BUFER: u8 = 1 << 6;
    /// ESTAT: late collision.
    pub const ESTAT_LATECOL: u8 = 1 << 4;
    /// ESTAT: receive busy.
    pub const ESTAT_RXBUSY: u8 = 1 << 2;
    /// ESTAT: transmit abort.
    pub const ESTAT_TXABRT: u8 = 1 << 1;
    /// ESTAT: oscillator start-up timer expired.
    pub const ESTAT_CLKRDY: u8 = 1 << 0;

    // EIE (Register 12-2) and EIR (Register 12-3) share bit positions.
    /// EIE: global interrupt enable.
    pub const EIE_INTIE: u8 = 1 << 7;
    /// EIE/EIR: receive packet pending.
    pub const INT_PKT: u8 = 1 << 6;
    /// EIE/EIR: DMA done.
    pub const INT_DMA: u8 = 1 << 5;
    /// EIE/EIR: link change.
    pub const INT_LINK: u8 = 1 << 4;
    /// EIE/EIR: transmit done.
    pub const INT_TX: u8 = 1 << 3;
    /// EIE/EIR: transmit error.
    pub const INT_TXER: u8 = 1 << 1;
    /// EIE/EIR: receive error.
    pub const INT_RXER: u8 = 1 << 0;

    // MACON1, Register 6-1.
    /// MACON1: allow pause frame transmission.
    pub const MACON1_TXPAUS: u8 = 1 << 3;
    /// MACON1: honour received pause frames.
    pub const MACON1_RXPAUS: u8 = 1 << 2;
    /// MACON1: MAC receive enable.
    pub const MACON1_MARXEN: u8 = 1 << 0;

    // MACON3, Register 6-2.
    /// MACON3: PADCFG = 001, pad short frames to 60 bytes and append CRC.
    pub const MACON3_PADCFG0: u8 = 1 << 5;
    /// MACON3: append CRC.
    pub const MACON3_TXCRCEN: u8 = 1 << 4;
    /// MACON3: huge frame enable.
    pub const MACON3_HFRMEN: u8 = 1 << 2;
    /// MACON3: frame length checking.
    pub const MACON3_FRMLNEN: u8 = 1 << 1;
    /// MACON3: MAC full duplex.
    pub const MACON3_FULDPX: u8 = 1 << 0;

    // MACON4, Register 6-3.
    /// MACON4: defer transmission (IEEE 802.3 conformance in half duplex).
    pub const MACON4_DEFER: u8 = 1 << 6;

    // MICMD, Register 3-3.
    /// MICMD: MII scan.
    pub const MICMD_MIISCAN: u8 = 1 << 1;
    /// MICMD: MII read.
    pub const MICMD_MIIRD: u8 = 1 << 0;

    // MISTAT, Register 3-4.
    /// MISTAT: read data not valid.
    pub const MISTAT_NVALID: u8 = 1 << 2;
    /// MISTAT: scan in progress.
    pub const MISTAT_SCAN: u8 = 1 << 1;
    /// MISTAT: MII busy.
    pub const MISTAT_BUSY: u8 = 1 << 0;

    // ERXFCON, Table 3-2 and section 8.0.
    /// ERXFCON: unicast filter.
    pub const ERXFCON_UCEN: u8 = 1 << 7;
    /// ERXFCON: AND/OR filter combination.
    pub const ERXFCON_ANDOR: u8 = 1 << 6;
    /// ERXFCON: discard packets with an invalid CRC.
    pub const ERXFCON_CRCEN: u8 = 1 << 5;
    /// ERXFCON: pattern match filter.
    pub const ERXFCON_PMEN: u8 = 1 << 4;
    /// ERXFCON: magic packet filter.
    pub const ERXFCON_MPEN: u8 = 1 << 3;
    /// ERXFCON: hash table filter.
    pub const ERXFCON_HTEN: u8 = 1 << 2;
    /// ERXFCON: multicast filter.
    pub const ERXFCON_MCEN: u8 = 1 << 1;
    /// ERXFCON: broadcast filter.
    pub const ERXFCON_BCEN: u8 = 1 << 0;

    // PHCON1, Register 11-1.
    /// PHCON1: PHY software reset.
    pub const PHCON1_PRST: u16 = 1 << 15;
    /// PHCON1: PHY loopback.
    pub const PHCON1_PLOOPBK: u16 = 1 << 14;
    /// PHCON1: PHY power down.
    pub const PHCON1_PPWRSV: u16 = 1 << 11;
    /// PHCON1: PHY full duplex.
    pub const PHCON1_PDPXMD: u16 = 1 << 8;

    // PHSTAT1, Register 3-5.
    /// PHSTAT1: full duplex capable (always set).
    pub const PHSTAT1_PFDPX: u16 = 1 << 12;
    /// PHSTAT1: half duplex capable (always set).
    pub const PHSTAT1_PHDPX: u16 = 1 << 11;
    /// PHSTAT1: latching link status (latches low).
    pub const PHSTAT1_LLSTAT: u16 = 1 << 2;
    /// PHSTAT1: latching jabber status (latches high).
    pub const PHSTAT1_JBSTAT: u16 = 1 << 1;

    // PHCON2, Register 6-5.
    /// PHCON2: force link up.
    pub const PHCON2_FRCLNK: u16 = 1 << 14;
    /// PHCON2: twisted-pair transmitter disable.
    pub const PHCON2_TXDIS: u16 = 1 << 13;
    /// PHCON2: jabber correction disable.
    pub const PHCON2_JABBER: u16 = 1 << 10;
    /// PHCON2: half-duplex loopback disable.
    pub const PHCON2_HDLDIS: u16 = 1 << 8;

    // PHSTAT2, Register 3-6.
    /// PHSTAT2: PHY transmitting.
    pub const PHSTAT2_TXSTAT: u16 = 1 << 13;
    /// PHSTAT2: PHY receiving.
    pub const PHSTAT2_RXSTAT: u16 = 1 << 12;
    /// PHSTAT2: collision.
    pub const PHSTAT2_COLSTAT: u16 = 1 << 11;
    /// PHSTAT2: link up (non-latching).
    pub const PHSTAT2_LSTAT: u16 = 1 << 10;
    /// PHSTAT2: full duplex status.
    pub const PHSTAT2_DPXSTAT: u16 = 1 << 9;
    /// PHSTAT2: receive polarity reversed.
    pub const PHSTAT2_PLRITY: u16 = 1 << 5;

    // PHIE, Register 12-4; PHIR, Register 12-5.
    /// PHIE: link change interrupt enable.
    pub const PHIE_PLNKIE: u16 = 1 << 4;
    /// PHIE: PHY global interrupt enable.
    pub const PHIE_PGEIE: u16 = 1 << 1;
    /// PHIR: link change flag (clears on read).
    pub const PHIR_PLNKIF: u16 = 1 << 4;
    /// PHIR: PHY global interrupt flag (clears on read).
    pub const PHIR_PGIF: u16 = 1 << 2;

    // Per-packet control byte, Figure 7-1.
    /// Control byte: override MACON3 with the bits below.
    pub const TXCTRL_POVERRIDE: u8 = 1 << 0;
    /// Control byte: append CRC (with POVERRIDE).
    pub const TXCTRL_PCRCEN: u8 = 1 << 1;
    /// Control byte: pad to 60 bytes (with POVERRIDE).
    pub const TXCTRL_PPADEN: u8 = 1 << 2;
    /// Control byte: huge frame (with POVERRIDE).
    pub const TXCTRL_PHUGEEN: u8 = 1 << 3;
}

/// A PHY register address, reached through the MII registers (section 3.3, Table 3-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PhyRegister(pub u8);

/// PHY control 1, `00h`.
pub const PHCON1: PhyRegister = PhyRegister(0x00);
/// PHY status 1, `01h`; read-only.
pub const PHSTAT1: PhyRegister = PhyRegister(0x01);
/// PHY identifier 1, `02h`; read-only, reads `0083h` (Table 3-3).
pub const PHID1: PhyRegister = PhyRegister(0x02);
/// PHY identifier 2, `03h`; read-only, reads `1400h` (Table 3-3).
pub const PHID2: PhyRegister = PhyRegister(0x03);
/// PHY control 2, `10h`.
pub const PHCON2: PhyRegister = PhyRegister(0x10);
/// PHY status 2, `11h`; read-only.
pub const PHSTAT2: PhyRegister = PhyRegister(0x11);
/// PHY interrupt enable, `12h`.
pub const PHIE: PhyRegister = PhyRegister(0x12);
/// PHY interrupt flags, `13h`; reading clears the flags (Register 12-5).
pub const PHIR: PhyRegister = PhyRegister(0x13);
/// PHY LED control, `14h`.
pub const PHLCON: PhyRegister = PhyRegister(0x14);
