//! Raw-SPI tests of the simulator itself, independent of the driver crate.

use super::*;
use proptest::prelude::*;

fn write(sim: &mut Enc28j60Sim, bytes: &[u8]) -> Result<(), SimError> {
    sim.write(bytes)
}

fn rcr(sim: &mut Enc28j60Sim, addr: u8, dummy: bool) -> Result<u8, SimError> {
    let mut buf = [addr, 0, 0];
    let n = if dummy { 3 } else { 2 };
    sim.transfer_in_place(&mut buf[..n])?;
    Ok(buf[n - 1])
}

fn select_bank(sim: &mut Enc28j60Sim, bank: u8) {
    write(sim, &[0xBF, 0x03]).unwrap(); // BFC ECON1
    if bank != 0 {
        write(sim, &[0x9F, bank]).unwrap(); // BFS ECON1
    }
}

#[test]
fn reset_values_match_table_3_2() {
    let sim = Enc28j60Sim::new();
    assert_eq!(sim.register(0, 0x08), 0xFA); // ERXSTL
    assert_eq!(sim.register(0, 0x09), 0x05); // ERXSTH
    assert_eq!(sim.register(0, 0x0B), 0x1F); // ERXNDH
    assert_eq!(sim.register(1, 0x18), 0xA1); // ERXFCON
    assert_eq!(sim.register(2, 0x0B), 0x06); // MAMXFLH
    assert_eq!(sim.register(3, 0x19), 0x10); // EPAUSH
    assert_eq!(sim.register(0, 0x1E), 0x80); // ECON2.AUTOINC
    assert_eq!(sim.phy_register(0x02), 0x0083); // PHID1
    assert_eq!(sim.phy_register(0x03), 0x1400); // PHID2
}

#[test]
fn rcr_eth_register_is_two_bytes() {
    let mut sim = Enc28j60Sim::new();
    assert_eq!(rcr(&mut sim, 0x1E, false).unwrap(), 0x80);
    assert_eq!(sim.transactions()[0].miso, vec![0x00, 0x80]);
}

#[test]
fn rcr_mac_register_shifts_dummy_byte_first() {
    let mut sim = Enc28j60Sim::new();
    select_bank(&mut sim, 2);
    // MAMXFLH resets to 06h.
    assert_eq!(rcr(&mut sim, 0x0B, true).unwrap(), 0x06);
    let t = sim.transactions().last().unwrap();
    assert_eq!(t.mosi, vec![0x0B, 0x00, 0x00]);
    assert_eq!(t.miso, vec![0x00, 0x00, 0x06]);
}

#[test]
fn rcr_with_too_many_bytes_is_rejected() {
    let mut sim = Enc28j60Sim::new();
    let mut buf = [0x1F, 0, 0];
    assert_eq!(
        sim.transfer_in_place(&mut buf),
        Err(SimError::ExtraBytes { command: 0x1F })
    );
}

#[test]
fn bank_switch_changes_what_an_address_means() {
    let mut sim = Enc28j60Sim::new();
    // Address 18h: unimplemented in bank 0, ERXFCON in bank 1.
    assert_eq!(rcr(&mut sim, 0x18, false).unwrap(), 0x00);
    select_bank(&mut sim, 1);
    assert_eq!(sim.bank(), 1);
    assert_eq!(rcr(&mut sim, 0x18, false).unwrap(), 0xA1);
}

#[test]
fn address_1a_is_never_accessible() {
    let mut sim = Enc28j60Sim::new();
    for bank in 0..4 {
        select_bank(&mut sim, bank);
        assert_eq!(
            rcr(&mut sim, 0x1A, false),
            Err(SimError::NoAccessAddress { bank })
        );
        assert_eq!(
            write(&mut sim, &[0x40 | 0x1A, 0]),
            Err(SimError::NoAccessAddress { bank })
        );
    }
}

#[test]
fn write_to_read_only_register_is_rejected() {
    let mut sim = Enc28j60Sim::new();
    select_bank(&mut sim, 1);
    // WCR EPKTCNT.
    assert_eq!(
        write(&mut sim, &[0x40 | 0x19, 5]),
        Err(SimError::ReadOnlyRegister { name: "EPKTCNT" })
    );
    select_bank(&mut sim, 3);
    assert_eq!(
        write(&mut sim, &[0x40 | 0x12, 1]),
        Err(SimError::ReadOnlyRegister { name: "EREVID" })
    );
}

#[test]
fn write_to_unimplemented_address_is_rejected() {
    let mut sim = Enc28j60Sim::new();
    assert_eq!(
        write(&mut sim, &[0x40 | 0x18, 1]),
        Err(SimError::WriteToUnimplemented {
            bank: 0,
            addr: 0x18
        })
    );
}

#[test]
fn setting_reserved_bits_is_rejected() {
    let mut sim = Enc28j60Sim::new();
    // ERDPTH has 5 implemented bits.
    assert_eq!(
        write(&mut sim, &[0x40 | 0x01, 0xFF]),
        Err(SimError::ReadOnlyBits {
            name: "ERDPTH",
            bits: 0xE0
        })
    );
    // EIR.PKTIF cannot be cleared by the host.
    assert_eq!(
        write(&mut sim, &[0xA0 | 0x1C, 0x40]),
        Err(SimError::ReadOnlyBits {
            name: "EIR",
            bits: 0x40
        })
    );
}

#[test]
fn bit_field_ops_on_mac_registers_are_rejected() {
    let mut sim = Enc28j60Sim::new();
    select_bank(&mut sim, 2);
    assert_eq!(
        write(&mut sim, &[0x80, 0x01]),
        Err(SimError::BitFieldOnNonEth { name: "MACON1" })
    );
}

#[test]
fn incomplete_and_unknown_commands_are_rejected() {
    let mut sim = Enc28j60Sim::new();
    assert_eq!(
        write(&mut sim, &[0x40 | 0x02]),
        Err(SimError::IncompleteCommand { command: 0x42 })
    );
    assert_eq!(
        write(&mut sim, &[0b110_00000]),
        Err(SimError::UnknownCommand(0xC0))
    );
    assert_eq!(
        write(&mut sim, &[0x3B]),
        Err(SimError::UnknownCommand(0x3B))
    );
    assert_eq!(
        write(&mut sim, &[0x40, 0x00, 0x00]),
        Err(SimError::ExtraBytes { command: 0x40 })
    );
    assert_eq!(sim.errors().len(), 4);
}

#[test]
fn bfs_and_bfc_or_and_notand() {
    let mut sim = Enc28j60Sim::new();
    write(&mut sim, &[0x9B, 0xF1]).unwrap(); // BFS EIE F1h
    assert_eq!(sim.register(0, 0x1B), 0xF1);
    write(&mut sim, &[0xBB, 0x11]).unwrap(); // BFC EIE 11h
    assert_eq!(sim.register(0, 0x1B), 0xE0);
}

#[test]
fn src_resets_registers_and_keeps_buffer() {
    let mut sim = Enc28j60Sim::new();
    write(&mut sim, &[0x42, 0x10]).unwrap(); // EWRPTL = 10h
    write(&mut sim, &[0x7A, 0xAB]).unwrap(); // WBM AB
    write(&mut sim, &[0x9F, 0x02]).unwrap(); // bank 2
    write(&mut sim, &[0xFF]).unwrap(); // SRC
    assert_eq!(sim.bank(), 0);
    assert_eq!(sim.register(0, 0x02), 0x00);
    assert_eq!(sim.buffer()[0x10], 0xAB);
    assert_eq!(
        write(&mut sim, &[0xFF, 0x00]),
        Err(SimError::ExtraBytes { command: 0xFF })
    );
}

#[test]
fn rbm_wraps_at_receive_end_and_wbm_wraps_at_1fff() {
    let mut sim = Enc28j60Sim::new();
    // ERXND = 0x1FFF at reset; set ERXST = 0x1000, ERXND = 0x10FF.
    write(&mut sim, &[0x48, 0x00]).unwrap();
    write(&mut sim, &[0x49, 0x10]).unwrap();
    write(&mut sim, &[0x4A, 0xFF]).unwrap();
    write(&mut sim, &[0x4B, 0x10]).unwrap();
    // EWRPT = 1FFFh, write two bytes: they land at 1FFFh and 0000h.
    write(&mut sim, &[0x42, 0xFF]).unwrap();
    write(&mut sim, &[0x43, 0x1F]).unwrap();
    write(&mut sim, &[0x7A, 0x11, 0x22]).unwrap();
    assert_eq!(sim.buffer()[0x1FFF], 0x11);
    assert_eq!(sim.buffer()[0x0000], 0x22);
    // ERDPT = 10FFh (= ERXND): next read comes from ERXST.
    write(&mut sim, &[0x40, 0xFF]).unwrap();
    write(&mut sim, &[0x41, 0x10]).unwrap();
    let mut buf = [0x3A, 0, 0];
    sim.transfer_in_place(&mut buf).unwrap();
    assert_eq!(sim.register(0, 0x00), 0x01);
    assert_eq!(sim.register(0, 0x01), 0x10);
}

#[test]
fn erxrdpt_low_byte_is_buffered_until_high_byte() {
    let mut sim = Enc28j60Sim::new();
    write(&mut sim, &[0x4C, 0x33]).unwrap();
    assert_eq!(sim.register(0, 0x0C), 0xFA);
    write(&mut sim, &[0x4D, 0x01]).unwrap();
    assert_eq!(sim.register(0, 0x0C), 0x33);
    assert_eq!(sim.register(0, 0x0D), 0x01);
}

#[test]
fn receive_buffer_pointers_locked_while_rxen() {
    let mut sim = Enc28j60Sim::new();
    write(&mut sim, &[0x9F, 0x04]).unwrap(); // BFS ECON1 RXEN
    assert_eq!(
        write(&mut sim, &[0x48, 0x00]),
        Err(SimError::ReceiveBufferChangedWhileEnabled)
    );
}

#[test]
fn clkrdy_and_mii_busy_countdowns() {
    let mut sim = Enc28j60Sim::with_config(SimConfig {
        clkrdy_after_reads: 2,
        mii_busy_reads: 1,
        ..SimConfig::default()
    });
    assert_eq!(rcr(&mut sim, 0x1D, false).unwrap() & 1, 0);
    assert_eq!(rcr(&mut sim, 0x1D, false).unwrap() & 1, 0);
    assert_eq!(rcr(&mut sim, 0x1D, false).unwrap() & 1, 1);

    select_bank(&mut sim, 2);
    write(&mut sim, &[0x40 | 0x14, 0x02]).unwrap(); // MIREGADR = PHID1
    write(&mut sim, &[0x40 | 0x12, 0x01]).unwrap(); // MICMD = MIIRD
    select_bank(&mut sim, 3);
    assert_eq!(rcr(&mut sim, 0x0A, true).unwrap(), 0x01);
    assert_eq!(rcr(&mut sim, 0x0A, true).unwrap(), 0x00);
    select_bank(&mut sim, 2);
    write(&mut sim, &[0x40 | 0x12, 0x00]).unwrap();
    assert_eq!(rcr(&mut sim, 0x18, true).unwrap(), 0x83);
    assert_eq!(rcr(&mut sim, 0x19, true).unwrap(), 0x00);
}

#[test]
fn phy_read_only_and_unimplemented() {
    let mut sim = Enc28j60Sim::new();
    select_bank(&mut sim, 2);
    write(&mut sim, &[0x40 | 0x14, 0x11]).unwrap(); // PHSTAT2
    write(&mut sim, &[0x40 | 0x16, 0x00]).unwrap();
    assert_eq!(
        write(&mut sim, &[0x40 | 0x17, 0x00]),
        Err(SimError::PhyReadOnly { addr: 0x11 })
    );
    write(&mut sim, &[0x40 | 0x14, 0x05]).unwrap();
    assert_eq!(
        write(&mut sim, &[0x40 | 0x12, 0x01]),
        Err(SimError::PhyUnimplemented { addr: 0x05 })
    );
}

#[test]
fn crc32_known_vector() {
    // The standard check value for CRC-32/ISO-HDLC over "123456789".
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn inject_rejected_when_receive_disabled() {
    let mut sim = Enc28j60Sim::new();
    assert_eq!(sim.inject_frame(&[0u8; 60]), Inject::ReceiveDisabled);
}

fn with_errata(errata: Errata) -> Enc28j60Sim {
    Enc28j60Sim::with_config(SimConfig {
        errata,
        ..SimConfig::default()
    })
}

/// ETXST = 0000h, ETXND = 003Ch: below the reset receive buffer (05FAh to 1FFFh).
fn set_tx_range(sim: &mut Enc28j60Sim) {
    for (addr, v) in [(0x04, 0x00), (0x05, 0x00), (0x06, 0x3C), (0x07, 0x00)] {
        write(sim, &[0x40 | addr, v]).unwrap();
    }
}

#[test]
fn errata_12_stall_after_abort_until_txrst() {
    let mut sim = with_errata(Errata {
        tx_stall_after_abort: true,
        ..Errata::default()
    });
    set_tx_range(&mut sim);
    sim.fail_next_transmit();
    write(&mut sim, &[0x9F, 0x08]).unwrap(); // BFS ECON1 TXRTS: aborts
    assert_eq!(sim.register(0, 0x1F) & 0x08, 0);
    assert!(sim.transmit_stalled());
    write(&mut sim, &[0xBC, 0x0A]).unwrap(); // BFC EIR TXIF TXERIF
    write(&mut sim, &[0x9F, 0x08]).unwrap(); // stalls
    assert_eq!(sim.register(0, 0x1F) & 0x08, 0x08, "TXRTS stays set");
    assert_eq!(sim.register(0, 0x1C) & 0x0A, 0, "no TXIF, no TXERIF");
    write(&mut sim, &[0x9F, 0x80]).unwrap(); // BFS ECON1 TXRST
    assert_eq!(sim.register(0, 0x1F) & 0x08, 0, "TXRST clears TXRTS");
    assert!(!sim.transmit_stalled());
    write(&mut sim, &[0xBF, 0x80]).unwrap();
    write(&mut sim, &[0x9F, 0x08]).unwrap();
    assert_eq!(sim.transmitted().len(), 1);
    assert_eq!(sim.transmit_attempts(), 3);
}

#[test]
fn errata_13_abort_leaves_txrts_set() {
    let mut sim = with_errata(Errata {
        abort_leaves_txrts_set: true,
        ..Errata::default()
    });
    set_tx_range(&mut sim);
    sim.late_collisions(1);
    write(&mut sim, &[0x9F, 0x08]).unwrap();
    assert_eq!(sim.register(0, 0x1F) & 0x08, 0x08, "TXRTS stays set");
    assert_eq!(sim.register(0, 0x1C) & 0x0A, 0x02, "TXERIF without TXIF");
    assert_eq!(sim.register(0, 0x1D) & 0x02, 0x02, "TXABRT");
    // Status vector at ETXND + 1: bit 29 (late collision) set, bit 23 (done) clear.
    let tsv = &sim.buffer()[0x3D..0x44];
    assert_eq!(tsv[3] & 0x20, 0x20);
    assert_eq!(tsv[2] & 0x80, 0);
}

#[test]
fn errata_14_even_erxrdpt_corrupts_next_header_only_with_fault() {
    for (fault, rdpt, corrupt) in [
        (true, 0x1FFEu16, true),
        (true, 0x1FFF, false),
        (false, 0x1FFE, false),
    ] {
        let mut sim = with_errata(Errata {
            even_erxrdpt_corrupts: fault,
            ..Errata::default()
        });
        select_bank(&mut sim, 2);
        write(&mut sim, &[0x40, 0x01]).unwrap(); // MACON1.MARXEN
        select_bank(&mut sim, 0);
        let [lo, hi] = rdpt.to_le_bytes();
        write(&mut sim, &[0x4C, lo]).unwrap(); // ERXRDPTL
        write(&mut sim, &[0x4D, hi]).unwrap(); // ERXRDPTH
        write(&mut sim, &[0x9F, 0x04]).unwrap(); // BFS ECON1 RXEN
        assert_eq!(sim.inject_frame(&[0x02; 60]), Inject::Accepted);
        // Header at ERXST (05FAh); the true next pointer is ERXWRPT.
        let next = u16::from_le_bytes([sim.buffer()[0x05FA], sim.buffer()[0x05FB]]);
        let wrpt = u16::from_le_bytes([sim.register(0, 0x0E), sim.register(0, 0x0F)]);
        assert_eq!(next != wrpt, corrupt, "fault {fault}, ERXRDPT {rdpt:#06x}");
        // Only the next packet is hit.
        assert_eq!(sim.inject_frame(&[0x02; 60]), Inject::Accepted);
        let second = usize::from(wrpt);
        let next2 = u16::from_le_bytes([sim.buffer()[second], sim.buffer()[second + 1]]);
        let wrpt2 = u16::from_le_bytes([sim.register(0, 0x0E), sim.register(0, 0x0F)]);
        assert_eq!(next2, wrpt2);
    }
}

proptest! {
    /// Whatever goes in through WBM comes back out through RBM, at any start address,
    /// outside the receive buffer.
    #[test]
    fn wbm_rbm_round_trip(start in 0u16..0x1000, data in proptest::collection::vec(any::<u8>(), 1..512)) {
        let mut sim = Enc28j60Sim::new();
        // Move the receive buffer out of the way: ERXST = 1800h, ERXND = 1FFFh.
        write(&mut sim, &[0x48, 0x00]).unwrap();
        write(&mut sim, &[0x49, 0x18]).unwrap();
        let [lo, hi] = start.to_le_bytes();
        write(&mut sim, &[0x42, lo]).unwrap();
        write(&mut sim, &[0x43, hi]).unwrap();
        let mut cmd = vec![0x7A];
        cmd.extend_from_slice(&data);
        write(&mut sim, &cmd).unwrap();
        write(&mut sim, &[0x40, lo]).unwrap();
        write(&mut sim, &[0x41, hi]).unwrap();
        let mut out = vec![0u8; data.len()];
        sim.transaction(&mut [Operation::Write(&[0x3A]), Operation::Read(&mut out)]).unwrap();
        prop_assert_eq!(out, data);
    }
}
