//! Static description of the control register space, written from DS39662E Table 3-1 (map),
//! Table 3-2 (bits and reset values) and the register definitions in sections 3, 6 and 12.
//!
//! This table is deliberately independent of the driver crate's register constants, so that a
//! wrong address in either place shows up as a test failure rather than agreeing with itself.

/// Register group (section 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// ETH registers (`E...`).
    Eth,
    /// MAC registers (`MA...`).
    Mac,
    /// MII registers (`MI...`).
    Mii,
}

/// What lives at one control address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// An implemented register.
    Reg {
        /// Datasheet name.
        name: &'static str,
        /// ETH, MAC or MII.
        group: Group,
        /// Bits the host may write with WCR or set with BFS.
        writable: u8,
        /// Bits the host may only clear (R/C in the register definition).
        clearable: u8,
        /// Value after a System Reset (Table 3-2).
        reset: u8,
    },
    /// Shown as `—` in Table 3-1: reads return 0, writes are ignored by the chip.
    Unimplemented,
    /// Shown as "Reserved" in Table 3-1: may be read, contents must not be changed.
    Reserved,
    /// Address `1Ah` in every bank: no read or write may be performed (section 3.1).
    NoAccess,
}

const fn reg(name: &'static str, group: Group, writable: u8, reset: u8) -> Slot {
    Slot::Reg {
        name,
        group,
        writable,
        clearable: 0,
        reset,
    }
}

const fn eth(name: &'static str, writable: u8, reset: u8) -> Slot {
    reg(name, Group::Eth, writable, reset)
}

const fn ro(name: &'static str, group: Group) -> Slot {
    reg(name, group, 0, 0)
}

const U: Slot = Slot::Unimplemented;
const R: Slot = Slot::Reserved;
const X: Slot = Slot::NoAccess;
const MAC: Group = Group::Mac;
const MII: Group = Group::Mii;

/// The five registers at `1Bh` to `1Fh` common to all banks.
pub const COMMON: [Slot; 5] = [
    // EIE, Register 12-2. Bit 2 reserved, maintain 0.
    eth("EIE", 0xFB, 0x00),
    // EIR, Register 12-3. PKTIF and LINKIF are read-only; DMAIF, TXIF, TXERIF, RXERIF are R/C.
    Slot::Reg {
        name: "EIR",
        group: Group::Eth,
        writable: 0,
        clearable: 0x2B,
        reset: 0x00,
    },
    // ESTAT, Register 12-1. BUFER, LATECOL, TXABRT are R/C. CLKRDY is shown R/W but is a
    // status bit; the simulator treats it as read-only.
    Slot::Reg {
        name: "ESTAT",
        group: Group::Eth,
        writable: 0,
        clearable: 0x52,
        reset: 0x00,
    },
    // ECON2, Register 3-2. Bit 4 reserved, bits 2-0 unimplemented.
    eth("ECON2", 0xE8, 0x80),
    // ECON1, Register 3-1.
    eth("ECON1", 0xFF, 0x00),
];

/// Banked addresses `00h` to `1Ah`, indexed `[bank][addr]`.
pub const BANKS: [[Slot; 27]; 4] = [
    // Bank 0.
    [
        eth("ERDPTL", 0xFF, 0xFA),
        eth("ERDPTH", 0x1F, 0x05),
        eth("EWRPTL", 0xFF, 0x00),
        eth("EWRPTH", 0x1F, 0x00),
        eth("ETXSTL", 0xFF, 0x00),
        eth("ETXSTH", 0x1F, 0x00),
        eth("ETXNDL", 0xFF, 0x00),
        eth("ETXNDH", 0x1F, 0x00),
        eth("ERXSTL", 0xFF, 0xFA),
        eth("ERXSTH", 0x1F, 0x05),
        eth("ERXNDL", 0xFF, 0xFF),
        eth("ERXNDH", 0x1F, 0x1F),
        eth("ERXRDPTL", 0xFF, 0xFA),
        eth("ERXRDPTH", 0x1F, 0x05),
        // Read-only, section 3.2.1.
        ro("ERXWRPTL", Group::Eth),
        ro("ERXWRPTH", Group::Eth),
        eth("EDMASTL", 0xFF, 0x00),
        eth("EDMASTH", 0x1F, 0x00),
        eth("EDMANDL", 0xFF, 0x00),
        eth("EDMANDH", 0x1F, 0x00),
        eth("EDMADSTL", 0xFF, 0x00),
        eth("EDMADSTH", 0x1F, 0x00),
        eth("EDMACSL", 0xFF, 0x00),
        eth("EDMACSH", 0xFF, 0x00),
        U,
        U,
        X,
    ],
    // Bank 1.
    [
        eth("EHT0", 0xFF, 0),
        eth("EHT1", 0xFF, 0),
        eth("EHT2", 0xFF, 0),
        eth("EHT3", 0xFF, 0),
        eth("EHT4", 0xFF, 0),
        eth("EHT5", 0xFF, 0),
        eth("EHT6", 0xFF, 0),
        eth("EHT7", 0xFF, 0),
        eth("EPMM0", 0xFF, 0),
        eth("EPMM1", 0xFF, 0),
        eth("EPMM2", 0xFF, 0),
        eth("EPMM3", 0xFF, 0),
        eth("EPMM4", 0xFF, 0),
        eth("EPMM5", 0xFF, 0),
        eth("EPMM6", 0xFF, 0),
        eth("EPMM7", 0xFF, 0),
        eth("EPMCSL", 0xFF, 0),
        eth("EPMCSH", 0xFF, 0),
        U,
        U,
        eth("EPMOL", 0xFF, 0),
        eth("EPMOH", 0x1F, 0),
        R,
        R,
        eth("ERXFCON", 0xFF, 0xA1),
        // Changed only through ECON2.PKTDEC, section 7.2.4.
        ro("EPKTCNT", Group::Eth),
        X,
    ],
    // Bank 2.
    [
        // MACON1, Register 6-1. Bit 4 reserved.
        reg("MACON1", MAC, 0x0F, 0x00),
        R,
        reg("MACON3", MAC, 0xFF, 0x00),
        // MACON4, Register 6-3. Bits 1-0 reserved, read-only.
        reg("MACON4", MAC, 0x70, 0x00),
        reg("MABBIPG", MAC, 0x7F, 0x00),
        U,
        reg("MAIPGL", MAC, 0x7F, 0x00),
        reg("MAIPGH", MAC, 0x7F, 0x00),
        reg("MACLCON1", MAC, 0x0F, 0x0F),
        reg("MACLCON2", MAC, 0x3F, 0x37),
        reg("MAMXFLL", MAC, 0xFF, 0x00),
        reg("MAMXFLH", MAC, 0xFF, 0x06),
        R,
        R,
        R,
        U,
        R,
        R,
        reg("MICMD", MII, 0x03, 0x00),
        U,
        reg("MIREGADR", MII, 0x1F, 0x00),
        R,
        reg("MIWRL", MII, 0xFF, 0x00),
        reg("MIWRH", MII, 0xFF, 0x00),
        ro("MIRDL", MII),
        ro("MIRDH", MII),
        X,
    ],
    // Bank 3.
    [
        reg("MAADR5", MAC, 0xFF, 0x00),
        reg("MAADR6", MAC, 0xFF, 0x00),
        reg("MAADR3", MAC, 0xFF, 0x00),
        reg("MAADR4", MAC, 0xFF, 0x00),
        reg("MAADR1", MAC, 0xFF, 0x00),
        reg("MAADR2", MAC, 0xFF, 0x00),
        eth("EBSTSD", 0xFF, 0x00),
        eth("EBSTCON", 0xFF, 0x00),
        eth("EBSTCSL", 0xFF, 0x00),
        eth("EBSTCSH", 0xFF, 0x00),
        // MISTAT, Register 3-4: read-only.
        ro("MISTAT", MII),
        U,
        U,
        U,
        U,
        U,
        U,
        U,
        // EREVID, Table 3-2 note 2: read-only. Reset value is set by the simulator config.
        ro("EREVID", Group::Eth),
        U,
        U,
        // ECOCON: bits 2-0; resets to 100 on POR (Table 3-2 note 3).
        eth("ECOCON", 0x07, 0x04),
        R,
        // EFLOCON: FCEN1:0 writable; FULDPXS is a status bit.
        eth("EFLOCON", 0x03, 0x00),
        eth("EPAUSL", 0xFF, 0x00),
        eth("EPAUSH", 0xFF, 0x10),
        X,
    ],
];

/// Look up the slot for `addr` (5 bits) in `bank`.
pub fn slot(bank: u8, addr: u8) -> Slot {
    let addr = addr & 0x1F;
    if addr >= 0x1B {
        COMMON[usize::from(addr - 0x1B)]
    } else {
        BANKS[usize::from(bank & 3)][usize::from(addr)]
    }
}

// Addresses the simulator gives behaviour to.
pub(crate) const ESTAT: u8 = 0x1D;
pub(crate) const ECON2: u8 = 0x1E;
pub(crate) const ECON1: u8 = 0x1F;
// Bank 0.
pub(crate) const ERDPTL: u8 = 0x00;
pub(crate) const EWRPTL: u8 = 0x02;
pub(crate) const ETXSTL: u8 = 0x04;
pub(crate) const ETXNDL: u8 = 0x06;
pub(crate) const ERXSTL: u8 = 0x08;
pub(crate) const ERXSTH: u8 = 0x09;
pub(crate) const ERXNDL: u8 = 0x0A;
pub(crate) const ERXNDH: u8 = 0x0B;
pub(crate) const ERXRDPTL: u8 = 0x0C;
pub(crate) const ERXRDPTH: u8 = 0x0D;
pub(crate) const ERXWRPTL: u8 = 0x0E;
// Bank 1.
pub(crate) const ERXFCON: u8 = 0x18;
pub(crate) const EPKTCNT: u8 = 0x19;
// Bank 2.
pub(crate) const MACON1: u8 = 0x00;
pub(crate) const MACON3: u8 = 0x02;
pub(crate) const MAMXFLL: u8 = 0x0A;
pub(crate) const MICMD: u8 = 0x12;
pub(crate) const MIREGADR: u8 = 0x14;
pub(crate) const MIWRL: u8 = 0x16;
pub(crate) const MIWRH: u8 = 0x17;
pub(crate) const MIRDL: u8 = 0x18;
pub(crate) const MIRDH: u8 = 0x19;
// Bank 3.
pub(crate) const MISTAT: u8 = 0x0A;
pub(crate) const EREVID: u8 = 0x12;

// PHY registers, Table 3-3.
pub(crate) const PHCON1: u8 = 0x00;
pub(crate) const PHSTAT1: u8 = 0x01;
pub(crate) const PHID1: u8 = 0x02;
pub(crate) const PHID2: u8 = 0x03;
pub(crate) const PHCON2: u8 = 0x10;
pub(crate) const PHSTAT2: u8 = 0x11;
pub(crate) const PHIE: u8 = 0x12;
pub(crate) const PHIR: u8 = 0x13;
pub(crate) const PHLCON: u8 = 0x14;
