//! ENC28J60 send, then receive of the same frame, against the simulator.
//!
//! Initialises the driver and sends one frame. The chip does not loop it back: this program,
//! acting as the test harness, takes the frame the simulator captured on transmit and injects
//! it into the simulator's receive FIFO, then the driver reads it out again. Simulator only; no
//! hardware.
//!
//! generated_by: Claude Opus 5.5 (claude-opus-5-5)

use enc28j60::{Config, Enc28j60};
use enc28j60_sim::{Enc28j60Sim, Inject, NoopDelay};

fn main() {
    // Fictional, locally administered MAC address.
    let mac = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
    let mut eth = Enc28j60::new(Enc28j60Sim::new());
    eth.init(&mut NoopDelay, &Config::new(mac)).expect("init");
    let init_frames = eth.spi_mut().take_transactions().len();
    println!("enc28j60: init done in {init_frames} SPI transactions");
    println!(
        "enc28j60: revision {:#04x}, link up {}",
        eth.revision().expect("revision"),
        eth.link_up(&mut NoopDelay).expect("link")
    );

    // Broadcast frame, EtherType 88B5 (IEEE local experimental), 46-byte payload.
    let mut frame = vec![0xFF; 6];
    frame.extend_from_slice(&mac);
    frame.extend_from_slice(&[0x88, 0xB5]);
    frame.extend((0u8..46).map(|i| i.wrapping_mul(7)));

    let status = eth.send(&frame).expect("send");
    println!(
        "enc28j60: sent {} bytes, TSV done={} broadcast={} bytes_on_wire={}",
        frame.len(),
        status.done(),
        status.broadcast(),
        status.total_bytes_on_wire()
    );
    let tx = eth.spi_mut().take_transmitted();
    let wire = &tx[0].data;
    println!("enc28j60: simulator captured {} bytes", wire.len());

    // The harness, not the chip, re-injects the captured frame.
    let injected = eth.spi_mut().inject_frame(wire);
    assert_eq!(injected, Inject::Accepted);
    println!(
        "enc28j60: harness re-injected the captured frame, EPKTCNT={}",
        eth.pending_packets().expect("count")
    );

    let mut buf = [0u8; 1514];
    let rx = eth.receive(&mut buf).expect("receive").expect("a packet");
    println!(
        "enc28j60: received {} bytes, received_ok={} broadcast={}",
        rx.len,
        rx.status.received_ok(),
        rx.status.broadcast()
    );
    let matches = buf[..rx.len] == frame[..];
    println!("enc28j60: received frame equals sent frame: {matches}");
    if !matches {
        std::process::exit(1);
    }
}
