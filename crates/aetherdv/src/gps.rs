//! A live position for this station from a GPS: a serial NMEA receiver (a
//! USB GPS) or an NMEA stream over TCP (GPS2IP and similar phone apps).
//!
//! Read only: nothing is ever written to the source. A source that can't
//! be opened, or goes quiet, is tried again every `RETRY`; a GPS problem
//! never stops the engine.

use std::io::Read;
use std::time::{Duration, Instant};

use aether_geo::{Fix, GeoError, Lines};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;

use crate::config::GpsConfig;

/// Wait before opening or connecting again.
pub const RETRY: Duration = Duration::from_secs(5);
/// A source that sends nothing for this long is reported, and a TCP
/// stream is reconnected.
const QUIET: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub enum GpsEvt {
    /// Opened or connected; `String` names the source.
    Up(String),
    /// A fix (GGA and RMC of the same second merged).
    Fix(Fix),
    /// Sentences arrive but carry no fix (sent once per change).
    NoFix(String),
    /// Can't open, lost, or quiet; retrying.
    Down(String),
}

/// Start reading the configured source. Events go to `tx`; the reader
/// stops when the engine drops the receiver.
pub fn spawn(cfg: &GpsConfig, tx: mpsc::Sender<GpsEvt>) {
    if let Some(path) = cfg.serial.clone() {
        let baud = cfg.baud;
        let _ = std::thread::Builder::new()
            .name("gps".into())
            .spawn(move || serial_loop(&path, baud, &tx));
    } else if let Some(addr) = cfg.tcp.clone() {
        tokio::spawn(async move { tcp_loop(&addr, &tx).await });
    }
}

/// Bytes in, events out.
#[derive(Default)]
pub struct Reader {
    lines: Lines,
    last: Option<Fix>,
    /// Whether the last fix-type sentence had a fix (None before any).
    fixed: Option<bool>,
}

impl Reader {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<GpsEvt> {
        let mut out = Vec::new();
        for line in self.lines.feed(bytes) {
            match aether_geo::parse_fix(&line) {
                Some(Ok(mut f)) => {
                    // GGA has the altitude, RMC course and speed: keep
                    // both for one second's fix.
                    if let Some(prev) = &self.last {
                        if prev.utc_secs.is_some() && prev.utc_secs == f.utc_secs {
                            f.alt_m = f.alt_m.or(prev.alt_m);
                            f.course_deg = f.course_deg.or(prev.course_deg);
                            f.speed_kmh = f.speed_kmh.or(prev.speed_kmh);
                        }
                    }
                    self.fixed = Some(true);
                    self.last = Some(f.clone());
                    out.push(GpsEvt::Fix(f));
                }
                Some(Err(GeoError::NoFix(why))) => {
                    if self.fixed != Some(false) {
                        out.push(GpsEvt::NoFix(why.to_string()));
                    }
                    self.fixed = Some(false);
                }
                // Other sentences, and damaged ones: skipped.
                _ => {}
            }
        }
        out
    }
}

fn serial_loop(path: &str, baud: u32, tx: &mpsc::Sender<GpsEvt>) {
    loop {
        let opened = serialport::new(path, baud)
            .timeout(Duration::from_millis(500))
            .open();
        match opened {
            Err(e) => {
                if tx
                    .blocking_send(GpsEvt::Down(format!("{path}: cannot open: {e}")))
                    .is_err()
                {
                    return;
                }
            }
            Ok(mut port) => {
                if tx
                    .blocking_send(GpsEvt::Up(format!("{path} @ {baud}")))
                    .is_err()
                {
                    return;
                }
                let mut reader = Reader::default();
                let mut buf = [0u8; 512];
                let mut heard = Instant::now();
                let mut quiet_told = false;
                loop {
                    match port.read(&mut buf) {
                        Ok(n) if n > 0 => {
                            heard = Instant::now();
                            quiet_told = false;
                            for e in reader.feed(&buf[..n]) {
                                if tx.blocking_send(e).is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(e) => {
                            if tx
                                .blocking_send(GpsEvt::Down(format!("{path}: {e}")))
                                .is_err()
                            {
                                return;
                            }
                            break;
                        }
                    }
                    if !quiet_told && heard.elapsed() > QUIET {
                        quiet_told = true;
                        let msg = format!(
                            "{path}: no data for {} s (check the baud rate: GPS receivers use 4800 or 9600)",
                            QUIET.as_secs()
                        );
                        if tx.blocking_send(GpsEvt::Down(msg)).is_err() {
                            return;
                        }
                    }
                }
            }
        }
        std::thread::sleep(RETRY);
    }
}

async fn tcp_loop(addr: &str, tx: &mpsc::Sender<GpsEvt>) {
    loop {
        let down = match tokio::time::timeout(QUIET, tokio::net::TcpStream::connect(addr)).await {
            Err(_) => format!("{addr}: no answer within {} s", QUIET.as_secs()),
            Ok(Err(e)) => format!("{addr}: cannot connect: {e}"),
            Ok(Ok(mut stream)) => {
                if tx.send(GpsEvt::Up(format!("tcp {addr}"))).await.is_err() {
                    return;
                }
                let mut reader = Reader::default();
                let mut buf = [0u8; 1024];
                loop {
                    match tokio::time::timeout(QUIET, stream.read(&mut buf)).await {
                        Err(_) => break format!("{addr}: no data for {} s", QUIET.as_secs()),
                        Ok(Ok(0)) => break format!("{addr}: the app closed the connection"),
                        Ok(Err(e)) => break format!("{addr}: {e}"),
                        Ok(Ok(n)) => {
                            for e in reader.feed(&buf[..n]) {
                                if tx.send(e).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        };
        if tx.send(GpsEvt::Down(down)).await.is_err() {
            return;
        }
        tokio::time::sleep(RETRY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(body: &str) -> String {
        format!("${body}*{:02X}\r\n", aether_geo::xor_checksum(body))
    }

    #[test]
    fn reader_merges_gga_and_rmc_and_reports_no_fix_once() {
        let mut r = Reader::default();
        let void = mk("GPRMC,192411,V,,,,,,,081226,,,N");
        let ev = r.feed(format!("{void}{void}").as_bytes());
        assert_eq!(ev, vec![GpsEvt::NoFix("RMC status is void".into())]);
        let gga = mk("GPGGA,192412,3344.940,N,08423.280,W,1,08,1.0,312.4,M,-31.0,M,,");
        let rmc = mk("GPRMC,192412,A,3344.940,N,08423.280,W,10.0,45.0,081226,,,A");
        let ev = r.feed(format!("{gga}{}{rmc}", mk("GPGSV,3,1,11")).as_bytes());
        assert_eq!(ev.len(), 2);
        let GpsEvt::Fix(f) = &ev[1] else {
            panic!("{ev:?}")
        };
        assert_eq!((f.alt_m, f.course_deg), (Some(312.4), Some(45.0)));
    }

    #[tokio::test]
    async fn tcp_stream_like_gps2ip() {
        // A server that sends NMEA to whoever connects, then closes.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let gga = mk("GNGGA,192412,3344.940,N,08423.280,W,1,08,1.0,312.4,M,-31.0,M,,");
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let (mut s, _) = l.accept().await.unwrap();
            for chunk in gga.as_bytes().chunks(7) {
                s.write_all(chunk).await.unwrap();
            }
        });
        let (tx, mut rx) = mpsc::channel(16);
        let cfg = GpsConfig {
            serial: None,
            baud: 4800,
            tcp: Some(addr.clone()),
            beacon_min: None,
            port: None,
            symbol: "/>".into(),
            comment: None,
        };
        spawn(&cfg, tx);
        assert_eq!(rx.recv().await, Some(GpsEvt::Up(format!("tcp {addr}"))));
        let Some(GpsEvt::Fix(f)) = rx.recv().await else {
            panic!("no fix")
        };
        assert!((f.lat - (33.0 + 44.94 / 60.0)).abs() < 1e-6);
        let Some(GpsEvt::Down(why)) = rx.recv().await else {
            panic!("no down")
        };
        assert!(why.contains("closed"), "{why}");
    }
}
