//! Driver tests against the simulator. Each test checks the driver's result and, where the
//! bus traffic is the point, the exact SPI bytes the simulator recorded.
//!
//! These tests run only against `enc28j60-sim`; no hardware was involved.

use enc28j60::regs::{self, bits::*};
use enc28j60::{
    Config, Enc28j60, Error, Interrupts, MAX_FRAME_LEN, RX_END, RX_START, TX_START, Wait,
};
use enc28j60_sim::{CountingDelay, Enc28j60Sim, Errata, Inject, NoopDelay, SimConfig, SimError};
use proptest::prelude::*;

/// Fictional, locally administered MAC address.
const MAC: [u8; 6] = [0x02, 0x12, 0x34, 0x56, 0x78, 0x9A];

fn ready(config: Config) -> Enc28j60<Enc28j60Sim> {
    let mut eth = Enc28j60::new(Enc28j60Sim::new());
    eth.init(&mut NoopDelay, &config).unwrap();
    eth.spi_mut().take_transactions();
    eth
}

fn mosi(eth: &Enc28j60<Enc28j60Sim>) -> Vec<Vec<u8>> {
    eth.spi().mosi_log()
}

fn sim_reg16(sim: &Enc28j60Sim, bank: u8, low: u8) -> u16 {
    u16::from_le_bytes([sim.register(bank, low), sim.register(bank, low + 1)])
}

/// A fictional frame: broadcast destination, our source, EtherType 88B5 (local experimental).
fn frame(len: usize) -> Vec<u8> {
    let mut f = vec![0xFF; 6];
    f.extend_from_slice(&MAC);
    f.extend_from_slice(&[0x88, 0xB5]);
    f.extend((0..).map(|i: u32| i as u8).take(len.saturating_sub(14)));
    f.truncate(len);
    f
}

#[test]
fn bank_switching_bytes() {
    let mut eth = Enc28j60::new(Enc28j60Sim::new());
    // Unknown bank: BFC ECON1 BSEL, then BFS ECON1 01, then RCR 18h.
    assert_eq!(eth.read_reg(regs::ERXFCON).unwrap(), 0xA1);
    // Same bank again: no switch.
    assert_eq!(eth.read_reg(regs::EPKTCNT).unwrap(), 0);
    // Common register: no switch.
    eth.read_reg(regs::ECON1).unwrap();
    // MAC register in bank 2: switch, then RCR with a dummy byte.
    assert_eq!(eth.read_reg(regs::MAMXFLL).unwrap(), 0x00);
    // Bank 0: BFC only.
    eth.read_reg(regs::ERDPTL).unwrap();
    assert_eq!(
        mosi(&eth),
        vec![
            vec![0xBF, 0x03],
            vec![0x9F, 0x01],
            vec![0x18, 0x00],
            vec![0x19, 0x00],
            vec![0x1F, 0x00],
            vec![0xBF, 0x03],
            vec![0x9F, 0x02],
            vec![0x0A, 0x00, 0x00],
            vec![0xBF, 0x03],
            vec![0x00, 0x00],
        ]
    );
    assert_eq!(eth.spi().bank(), 0);
}

#[test]
fn write_reg16_writes_low_byte_first() {
    let mut eth = ready(Config::new(MAC));
    // init ends in bank 3 (MISTAT poll), so the driver first selects bank 0 with BFC alone.
    eth.write_reg16(regs::ERXRDPTL, 0x0123).unwrap();
    assert_eq!(
        mosi(&eth),
        vec![vec![0xBF, 0x03], vec![0x4C, 0x23], vec![0x4D, 0x01]]
    );
    assert_eq!(sim_reg16(eth.spi(), 0, 0x0C), 0x0123);
}

#[test]
fn bit_field_ops_refuse_mac_registers_without_bus_traffic() {
    let mut eth = ready(Config::new(MAC));
    assert_eq!(
        eth.bit_set(regs::MACON1, 1),
        Err(Error::NotEthRegister(regs::MACON1))
    );
    assert_eq!(
        eth.bit_clear(regs::MICMD, 1),
        Err(Error::NotEthRegister(regs::MICMD))
    );
    assert!(eth.spi().transactions().is_empty());
}

#[test]
fn simulator_rejection_reaches_the_caller() {
    let mut eth = ready(Config::new(MAC));
    assert_eq!(
        eth.write_reg(regs::EPKTCNT, 1),
        Err(Error::Spi(SimError::ReadOnlyRegister { name: "EPKTCNT" }))
    );
    assert_eq!(
        eth.write_reg16(regs::ERXSTL, 0x0100),
        Err(Error::Spi(SimError::ReceiveBufferChangedWhileEnabled))
    );
}

#[test]
fn init_sequence_bytes_half_duplex() {
    let mut eth = Enc28j60::new(Enc28j60Sim::new());
    eth.init(&mut NoopDelay, &Config::new(MAC)).unwrap();
    let log = mosi(&eth);
    let expected_prefix: Vec<Vec<u8>> = vec![
        vec![0xFF],       // SRC
        vec![0x1D, 0x00], // RCR ESTAT (CLKRDY)
        vec![0x9E, 0x80], // BFS ECON2 AUTOINC
        vec![0x48, 0x00], // ERXSTL
        vec![0x49, 0x00], // ERXSTH
        vec![0x4A, 0xFF], // ERXNDL
        vec![0x4B, 0x19], // ERXNDH
        vec![0x4C, 0xFF], // ERXRDPTL (odd, errata)
        vec![0x4D, 0x19], // ERXRDPTH
        vec![0x44, 0x00], // ETXSTL
        vec![0x45, 0x1A], // ETXSTH
        vec![0xBF, 0x03], // bank 1
        vec![0x9F, 0x01],
        vec![0x58, 0xA1], // ERXFCON
        vec![0xBF, 0x03], // bank 2
        vec![0x9F, 0x02],
        vec![0x40, 0x01], // MACON1 MARXEN
        vec![0x42, 0x32], // MACON3 PADCFG0 TXCRCEN FRMLNEN
        vec![0x43, 0x40], // MACON4 DEFER
        vec![0x4A, 0xEE], // MAMXFLL 1518
        vec![0x4B, 0x05], // MAMXFLH
        vec![0x44, 0x12], // MABBIPG
        vec![0x46, 0x12], // MAIPGL
        vec![0x47, 0x0C], // MAIPGH
        vec![0xBF, 0x03], // bank 3
        vec![0x9F, 0x03],
        vec![0x44, MAC[0]], // MAADR1
        vec![0x45, MAC[1]], // MAADR2
        vec![0x42, MAC[2]], // MAADR3
        vec![0x43, MAC[3]], // MAADR4
        vec![0x40, MAC[4]], // MAADR5
        vec![0x41, MAC[5]], // MAADR6
    ];
    assert_eq!(&log[..expected_prefix.len()], &expected_prefix[..]);
    // Last command: BFS ECON1 RXEN.
    assert_eq!(log.last().unwrap(), &vec![0x9F, 0x04]);

    let sim = eth.spi();
    assert_eq!(sim_reg16(sim, 0, 0x08), RX_START);
    assert_eq!(sim_reg16(sim, 0, 0x0A), RX_END);
    assert_eq!(sim_reg16(sim, 0, 0x0C), RX_END);
    assert_eq!(sim_reg16(sim, 0, 0x04), TX_START);
    assert_eq!(sim_reg16(sim, 2, 0x0A), 1518);
    assert_eq!(sim.phy_register(0x00), 0);
    assert_eq!(sim.phy_register(0x10), PHCON2_HDLDIS);
    assert_ne!(sim.register(0, 0x1F) & ECON1_RXEN, 0);
    assert!(sim.errors().is_empty());
    assert_eq!(eth.mac_address().unwrap(), MAC);
}

#[test]
fn init_full_duplex_sets_matching_mac_and_phy_bits() {
    let eth = ready(Config {
        full_duplex: true,
        ..Config::new(MAC)
    });
    let sim = eth.spi();
    assert_eq!(
        sim.register(2, 0x00),
        MACON1_MARXEN | MACON1_TXPAUS | MACON1_RXPAUS
    );
    assert_eq!(sim.register(2, 0x02) & MACON3_FULDPX, MACON3_FULDPX);
    assert_eq!(sim.register(2, 0x04), 0x15);
    assert_eq!(sim.phy_register(0x00), PHCON1_PDPXMD);
    // PHSTAT2.DPXSTAT follows PDPXMD.
    assert_ne!(sim.phy_register(0x11) & PHSTAT2_DPXSTAT, 0);
}

#[test]
fn init_waits_for_clkrdy_and_times_out() {
    let sim = Enc28j60Sim::with_config(SimConfig {
        clkrdy_after_reads: 3,
        ..SimConfig::default()
    });
    let mut eth = Enc28j60::new(sim);
    eth.init(&mut NoopDelay, &Config::new(MAC)).unwrap();
    let estat_reads = mosi(&eth)
        .iter()
        .filter(|t| t == &&vec![0x1D, 0x00])
        .count();
    assert_eq!(estat_reads, 4);

    let sim = Enc28j60Sim::with_config(SimConfig {
        clkrdy_after_reads: u32::MAX,
        ..SimConfig::default()
    });
    let mut eth = Enc28j60::new(sim);
    assert_eq!(
        eth.init(&mut NoopDelay, &Config::new(MAC)),
        Err(Error::Timeout(Wait::ClockReady))
    );
}

#[test]
fn phy_read_bytes_and_wait() {
    let mut eth = ready(Config::new(MAC));
    eth.forget_bank();
    let mut delay = CountingDelay::default();
    assert_eq!(eth.read_phy(&mut delay, regs::PHID1).unwrap(), 0x0083);
    assert!(delay.total_ns >= 10_240);
    assert_eq!(
        mosi(&eth),
        vec![
            vec![0xBF, 0x03],
            vec![0x9F, 0x02],
            vec![0x54, 0x02], // MIREGADR = PHID1
            vec![0x52, 0x01], // MICMD = MIIRD
            vec![0xBF, 0x03], // bank 3
            vec![0x9F, 0x03],
            vec![0x0A, 0x00, 0x00], // MISTAT, dummy byte first
            vec![0xBF, 0x03],       // back to bank 2
            vec![0x9F, 0x02],
            vec![0x52, 0x00],       // MICMD = 0
            vec![0x18, 0x00, 0x00], // MIRDL
            vec![0x19, 0x00, 0x00], // MIRDH
        ]
    );
    assert_eq!(eth.read_phy(&mut delay, regs::PHID2).unwrap(), 0x1400);
}

#[test]
fn phy_read_polls_mistat_busy() {
    let mut eth = Enc28j60::new(Enc28j60Sim::with_config(SimConfig {
        mii_busy_reads: 2,
        ..SimConfig::default()
    }));
    eth.init(&mut NoopDelay, &Config::new(MAC)).unwrap();
    eth.spi_mut().take_transactions();
    eth.read_phy(&mut NoopDelay, regs::PHCON2).unwrap();
    let mistat_reads = mosi(&eth)
        .iter()
        .filter(|t| t == &&vec![0x0A, 0x00, 0x00])
        .count();
    assert_eq!(mistat_reads, 3);
}

#[test]
fn phy_write_reaches_the_phy_and_read_only_is_refused() {
    let mut eth = ready(Config::new(MAC));
    eth.write_phy(&mut NoopDelay, regs::PHLCON, 0x3476).unwrap();
    assert_eq!(eth.spi().phy_register(0x14), 0x3476);
    assert_eq!(
        eth.write_phy(&mut NoopDelay, regs::PHID1, 0),
        Err(Error::Spi(SimError::PhyReadOnly { addr: 0x02 }))
    );
}

#[test]
fn revision_reads_erevid() {
    let mut eth = ready(Config::new(MAC));
    assert_eq!(eth.revision().unwrap(), 0x06);
}

#[test]
fn send_writes_control_byte_and_frame_then_requests_transmit() {
    let mut eth = ready(Config::new(MAC));
    let f = frame(42);
    let status = eth.send(&f).unwrap();
    assert!(status.done());
    assert!(status.broadcast());
    // Padded to 60 bytes, plus 4 bytes of CRC (MACON3 PADCFG = 001, TXCRCEN).
    assert_eq!(status.byte_count(), 64);

    let log = mosi(&eth);
    let mut wbm = vec![0x7A, 0x00];
    wbm.extend_from_slice(&f);
    assert!(log.contains(&wbm), "WBM with control byte 00h and frame");
    // Errata transmit reset, then clear TXIF and TXERIF.
    let pos = log.iter().position(|t| t == &vec![0x9F, 0x80]).unwrap();
    assert_eq!(log[pos + 1], vec![0xBF, 0x80]);
    assert_eq!(log[pos + 2], vec![0xBC, 0x0A]);
    assert!(log.contains(&vec![0x9F, 0x08]), "BFS ECON1 TXRTS");

    let sim = eth.spi();
    assert_eq!(sim_reg16(sim, 0, 0x04), TX_START);
    assert_eq!(sim_reg16(sim, 0, 0x06), TX_START + 42);
    let sent = eth.spi_mut().take_transmitted();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].control, 0x00);
    assert_eq!(sent[0].data, f);
}

#[test]
fn send_rejects_bad_lengths() {
    let mut eth = ready(Config::new(MAC));
    assert_eq!(eth.send(&[]), Err(Error::InvalidFrameLength(0)));
    assert_eq!(
        eth.send(&[0; MAX_FRAME_LEN + 1]),
        Err(Error::InvalidFrameLength(MAX_FRAME_LEN + 1))
    );
    assert!(eth.spi().transactions().is_empty());
}

#[test]
fn send_reports_abort() {
    let mut eth = ready(Config::new(MAC));
    eth.spi_mut().fail_next_transmit();
    match eth.send(&frame(60)) {
        Err(Error::TransmitAborted(tsv)) => assert!(!tsv.done()),
        other => panic!("expected abort, got {other:?}"),
    }
    let flags = eth.interrupt_flags().unwrap();
    assert!(flags.contains(Interrupts::TX_ERROR));
    // The driver cleared TXABRT; the next send succeeds.
    assert_eq!(eth.spi().register(0, 0x1D) & ESTAT_TXABRT, 0);
    assert!(eth.send(&frame(60)).unwrap().done());
}

#[test]
fn receive_none_when_empty() {
    let mut eth = ready(Config::new(MAC));
    let mut buf = [0u8; 1518];
    assert_eq!(eth.receive(&mut buf).unwrap(), None);
    // EPKTCNT in bank 1.
    assert_eq!(
        mosi(&eth),
        vec![vec![0xBF, 0x03], vec![0x9F, 0x01], vec![0x19, 0x00]]
    );
}

#[test]
fn receive_one_packet_and_free_it() {
    let mut eth = ready(Config::new(MAC));
    let f = frame(100);
    assert_eq!(eth.spi_mut().inject_frame(&f), Inject::Accepted);
    assert!(eth.interrupt_flags().unwrap().contains(Interrupts::PACKET));
    eth.spi_mut().take_transactions();

    let mut buf = [0u8; 1518];
    let got = eth.receive(&mut buf).unwrap().unwrap();
    assert_eq!(&buf[..got.len], &f[..]);
    assert!(got.status.received_ok());
    assert!(got.status.broadcast());
    assert!(!got.status.crc_error());

    // 6-byte header + 100 data + 4 CRC = 110, already even: next packet at 110.
    let log = mosi(&eth);
    assert!(log.contains(&vec![0x3A, 0, 0, 0, 0, 0, 0]), "RBM header");
    assert!(log.contains(&vec![0x4C, 109]), "ERXRDPTL = next - 1");
    assert!(log.contains(&vec![0x4D, 0]));
    assert_eq!(log.last().unwrap(), &vec![0x9E, ECON2_PKTDEC]);

    let sim = eth.spi();
    assert_eq!(sim.register(1, 0x19), 0, "EPKTCNT");
    assert_eq!(sim.register(0, 0x1C) & INT_PKT, 0, "PKTIF cleared");
    assert_eq!(eth.receive(&mut buf).unwrap(), None);
}

#[test]
fn receive_into_small_buffer_drops_and_frees() {
    let mut eth = ready(Config::new(MAC));
    eth.spi_mut().inject_frame(&frame(200));
    eth.spi_mut().inject_frame(&frame(50));
    let mut small = [0u8; 64];
    assert_eq!(
        eth.receive(&mut small),
        Err(Error::BufferTooSmall { needed: 200 })
    );
    assert_eq!(eth.pending_packets().unwrap(), 1);
    let got = eth.receive(&mut small).unwrap().unwrap();
    assert_eq!(&small[..got.len], &frame(50)[..]);
}

#[test]
fn receive_reports_crc_error_when_filter_off() {
    let mut eth = ready(Config {
        rx_filter: ERXFCON_UCEN | ERXFCON_BCEN,
        ..Config::new(MAC)
    });
    let mut bad = frame(64);
    bad.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    assert_eq!(eth.spi_mut().inject_frame_with_crc(&bad), Inject::Accepted);
    let mut buf = [0u8; 1518];
    let got = eth.receive(&mut buf).unwrap().unwrap();
    assert!(got.status.crc_error());
    assert!(!got.status.received_ok());
    assert_eq!(got.len, 64);
}

#[test]
fn crc_filter_drops_bad_frames() {
    let mut eth = ready(Config::new(MAC));
    let mut bad = frame(64);
    bad.extend_from_slice(&[0, 0, 0, 0]);
    assert_eq!(
        eth.spi_mut().inject_frame_with_crc(&bad),
        Inject::FilteredBadCrc
    );
    assert_eq!(eth.pending_packets().unwrap(), 0);
}

#[test]
fn full_buffer_sets_rx_error_flag() {
    let mut eth = ready(Config::new(MAC));
    let mut accepted = 0;
    while eth.spi_mut().inject_frame(&frame(1514)) == Inject::Accepted {
        accepted += 1;
    }
    // 6656-byte FIFO, 1524 bytes per packet with header and CRC.
    assert_eq!(accepted, 4);
    assert!(
        eth.interrupt_flags()
            .unwrap()
            .contains(Interrupts::RX_ERROR)
    );
    eth.clear_interrupt_flags(Interrupts::RX_ERROR).unwrap();
    assert!(
        !eth.interrupt_flags()
            .unwrap()
            .contains(Interrupts::RX_ERROR)
    );
}

#[test]
fn link_status_and_link_change_interrupt() {
    let mut eth = ready(Config::new(MAC));
    let mut d = NoopDelay;
    assert!(eth.link_up(&mut d).unwrap());
    eth.spi_mut().set_link(false);
    assert!(!eth.link_up(&mut d).unwrap());
    // Without PHIE enabled, LINKIF stays clear (section 12.1.5).
    assert!(!eth.interrupt_flags().unwrap().contains(Interrupts::LINK));
    assert!(eth.clear_link_change(&mut d).unwrap());

    eth.enable_link_change_interrupt(&mut d).unwrap();
    eth.set_interrupt_enable(Interrupts::LINK, true).unwrap();
    eth.spi_mut().set_link(true);
    assert!(eth.interrupt_flags().unwrap().contains(Interrupts::LINK));
    assert!(eth.spi().interrupt_asserted());
    assert!(eth.clear_link_change(&mut d).unwrap());
    assert!(!eth.interrupt_flags().unwrap().contains(Interrupts::LINK));
    assert!(!eth.spi().interrupt_asserted());
    assert!(!eth.clear_link_change(&mut d).unwrap());
}

#[test]
fn tx_interrupt_flag_set_and_cleared() {
    let mut eth = ready(Config::new(MAC));
    eth.set_interrupt_enable(Interrupts::TX | Interrupts::PACKET, true)
        .unwrap();
    assert_eq!(eth.spi().register(0, 0x1B), EIE_INTIE | INT_TX | INT_PKT);
    eth.send(&frame(60)).unwrap();
    assert!(eth.interrupt_flags().unwrap().contains(Interrupts::TX));
    assert!(eth.spi().interrupt_asserted());
    eth.spi_mut().take_transactions();
    // PACKET is not host-clearable and is masked out.
    eth.clear_interrupt_flags(Interrupts::TX | Interrupts::PACKET)
        .unwrap();
    assert_eq!(mosi(&eth), vec![vec![0xBC, INT_TX]]);
    assert!(!eth.interrupt_flags().unwrap().contains(Interrupts::TX));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// A frame of any legal length goes out unchanged, and the same bytes received come back
    /// unchanged with a good status.
    #[test]
    fn packet_round_trip(data in proptest::collection::vec(any::<u8>(), 1..=MAX_FRAME_LEN)) {
        let mut eth = ready(Config::new(MAC));
        let tsv = eth.send(&data).unwrap();
        prop_assert!(tsv.done());
        prop_assert_eq!(usize::from(tsv.byte_count()), data.len().max(60) + 4);
        let sent = eth.spi_mut().take_transmitted();
        prop_assert_eq!(&sent[0].data, &data);

        prop_assert_eq!(eth.spi_mut().inject_frame(&sent[0].data), Inject::Accepted);
        let mut buf = vec![0u8; MAX_FRAME_LEN];
        let got = eth.receive(&mut buf).unwrap().unwrap();
        prop_assert_eq!(&buf[..got.len], &data[..]);
        prop_assert!(got.status.received_ok());
        prop_assert!(eth.spi().errors().is_empty());
    }

    /// Many packets of random length through the circular FIFO, in batches, so the write and
    /// read pointers wrap at ERXND several times. Order and contents survive.
    #[test]
    fn receive_fifo_wraps(
        lens in proptest::collection::vec(1usize..=MAX_FRAME_LEN, 1..40),
        batch in 1usize..5,
        seed in any::<u8>(),
    ) {
        let mut eth = ready(Config::new(MAC));
        let mut buf = vec![0u8; MAX_FRAME_LEN];
        let mut queue = std::collections::VecDeque::new();
        for (i, len) in lens.iter().enumerate() {
            let f: Vec<u8> = (0..*len).map(|j| (j as u8).wrapping_mul(31) ^ seed ^ i as u8).collect();
            if eth.spi_mut().inject_frame(&f) == Inject::Accepted {
                queue.push_back(f);
            }
            if queue.len() >= batch {
                while let Some(want) = queue.pop_front() {
                    let got = eth.receive(&mut buf).unwrap().unwrap();
                    prop_assert_eq!(&buf[..got.len], &want[..]);
                }
            }
        }
        while let Some(want) = queue.pop_front() {
            let got = eth.receive(&mut buf).unwrap().unwrap();
            prop_assert_eq!(&buf[..got.len], &want[..]);
        }
        prop_assert_eq!(eth.receive(&mut buf).unwrap(), None);
        prop_assert!(eth.spi().errors().is_empty());
    }
}

fn ready_with_errata(errata: Errata) -> Enc28j60<Enc28j60Sim> {
    let mut eth = Enc28j60::new(Enc28j60Sim::with_config(SimConfig {
        errata,
        ..SimConfig::default()
    }));
    eth.init(&mut NoopDelay, &Config::new(MAC)).unwrap();
    eth.spi_mut().take_transactions();
    eth
}

fn econ1(eth: &Enc28j60<Enc28j60Sim>) -> u8 {
    eth.spi().register(0, 0x1F)
}

/// Errata issue 12: with the transmit logic stalled after an abort, the next send must still go
/// out. Leaving out the TXRST pulse before TXRTS makes the second send time out.
#[test]
fn send_after_abort_survives_stalled_transmit_logic() {
    let mut eth = ready_with_errata(Errata {
        tx_stall_after_abort: true,
        ..Errata::default()
    });
    eth.spi_mut().fail_next_transmit();
    assert!(matches!(
        eth.send(&frame(60)),
        Err(Error::TransmitAborted(_))
    ));
    assert!(eth.spi().transmit_stalled());
    assert!(eth.send(&frame(60)).unwrap().done());
    assert_eq!(eth.spi_mut().take_transmitted().len(), 1);
    assert!(eth.spi().errors().is_empty());
}

/// Errata issue 13: an abort that leaves TXRTS set with TXIF clear. The driver must see
/// TXERIF, clear TXRTS itself and report the abort; the next send must succeed. Polling
/// TXRTS, or waiting for it to clear before the reset, wedges both sends.
#[test]
fn abort_with_stuck_txrts_is_reported_and_recovered() {
    let mut eth = ready_with_errata(Errata {
        abort_leaves_txrts_set: true,
        ..Errata::default()
    });
    eth.spi_mut().fail_next_transmit();
    match eth.send(&frame(60)) {
        Err(Error::TransmitAborted(tsv)) => assert!(!tsv.done()),
        other => panic!("expected abort, got {other:?}"),
    }
    assert_eq!(econ1(&eth) & ECON1_TXRTS, 0, "driver cleared TXRTS");
    assert!(eth.send(&frame(60)).unwrap().done());
    assert_eq!(eth.spi_mut().take_transmitted().len(), 1);
}

/// A transmit request that never completes times out, the driver clears TXRTS, and the next
/// send recovers through the TXRST pulse.
#[test]
fn hung_transmit_times_out_then_recovers() {
    let mut eth = ready(Config::new(MAC));
    eth.spi_mut().stall_next_transmit();
    assert_eq!(
        eth.send(&frame(60)),
        Err(Error::Timeout(Wait::TransmitDone))
    );
    assert_eq!(econ1(&eth) & ECON1_TXRTS, 0, "driver cleared TXRTS");
    assert!(eth.send(&frame(60)).unwrap().done());
    assert_eq!(eth.spi_mut().take_transmitted().len(), 1);
}

/// Errata issue 13, Example 1: a late collision is retried after a transmit reset.
#[test]
fn late_collision_is_retried() {
    let mut eth = ready_with_errata(Errata {
        tx_stall_after_abort: true,
        abort_leaves_txrts_set: true,
        ..Errata::default()
    });
    eth.spi_mut().late_collisions(3);
    let tsv = eth.send(&frame(60)).unwrap();
    assert!(tsv.done());
    assert!(!tsv.late_collision());
    assert_eq!(eth.spi().transmit_attempts(), 4);
    assert_eq!(eth.spi_mut().take_transmitted().len(), 1);
    assert_eq!(eth.spi().register(0, 0x1D) & ESTAT_TXABRT, 0);
}

/// Example 1 retries at most 16 times after the first attempt, then gives up.
#[test]
fn late_collision_retries_are_bounded() {
    let mut eth = ready_with_errata(Errata {
        abort_leaves_txrts_set: true,
        ..Errata::default()
    });
    eth.spi_mut().late_collisions(1000);
    match eth.send(&frame(60)) {
        Err(Error::TransmitAborted(tsv)) => assert!(tsv.late_collision()),
        other => panic!("expected abort, got {other:?}"),
    }
    assert_eq!(eth.spi().transmit_attempts(), 1 + 16);
    assert!(eth.spi().transmitted().is_empty());
    assert_eq!(econ1(&eth) & ECON1_TXRTS, 0);
}

/// An abort without a late collision is not retried.
#[test]
fn other_aborts_are_not_retried() {
    let mut eth = ready(Config::new(MAC));
    eth.spi_mut().fail_next_transmit();
    assert!(matches!(
        eth.send(&frame(60)),
        Err(Error::TransmitAborted(_))
    ));
    assert_eq!(eth.spi().transmit_attempts(), 1);
}

/// Errata issue 14: with the corruption modelled, frames through the FIFO, including the
/// wrap back to ERXST, come back intact only if the driver writes odd ERXRDPT values.
#[test]
fn receive_survives_even_erxrdpt_corruption_fault() {
    let mut eth = ready_with_errata(Errata {
        even_erxrdpt_corrupts: true,
        ..Errata::default()
    });
    let mut buf = vec![0u8; MAX_FRAME_LEN];
    for round in 0..12u8 {
        let sent: Vec<Vec<u8>> = (0..3)
            .map(|i| {
                let mut f = frame(300 + usize::from(round) * 7 + i * 2);
                f[20] = round;
                f
            })
            .collect();
        for f in &sent {
            assert_eq!(eth.spi_mut().inject_frame(f), Inject::Accepted);
        }
        for f in &sent {
            let got = eth.receive(&mut buf).unwrap().unwrap();
            assert_eq!(&buf[..got.len], &f[..]);
            assert!(got.status.received_ok());
        }
    }
    assert!(eth.spi().errors().is_empty());
}

/// A next packet pointer that is odd or past ERXND is reported, not followed.
#[test]
fn corrupt_receive_header_is_reported() {
    for bad in [0x0065u16, RX_END + 1, 0x1FFE] {
        let mut eth = ready(Config::new(MAC));
        assert_eq!(eth.spi_mut().inject_frame(&frame(100)), Inject::Accepted);
        // The header of the first packet sits at RX_START.
        let at = usize::from(RX_START);
        eth.spi_mut().buffer_mut()[at..at + 2].copy_from_slice(&bad.to_le_bytes());
        let mut buf = [0u8; 1518];
        assert_eq!(
            eth.receive(&mut buf),
            Err(Error::CorruptReceiveHeader { next_packet: bad })
        );
    }
}
