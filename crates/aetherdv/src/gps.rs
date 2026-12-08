//! A live position for this station from a GPS: a serial NMEA receiver (a
//! USB GPS), or a phone app such as GPS2IP over the network. The phone
//! either listens (`tcp`, GPS2IP "Socket") or sends to this computer
//! (`listen`, `udp`, `websocket`: GPS2IP "TCP Client", "UDP Client",
//! "UDP Push - Multicast", "TAIP UDP Server" and "WebSocket").
//!
//! Read only: nothing is ever written to the source. A source that can't
//! be opened, or goes quiet, is tried again every `RETRY`; a GPS problem
//! never stops the engine.

use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aether_geo::{Fix, GeoError, Lines};
use futures_util::StreamExt;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tungstenite::Message;

use crate::config::{GpsConfig, GpsSource};

/// Wait before opening or connecting again.
pub const RETRY: Duration = Duration::from_secs(5);
/// A source that sends nothing for this long is reported, and a TCP
/// stream is reconnected.
const QUIET: Duration = Duration::from_secs(10);
/// Lines without a position before we say what the data looks like.
const UNKNOWN_LINES: u32 = 30;
/// Largest datagram or WebSocket message read.
const MAX_PACKET: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum GpsEvt {
    /// Opened or connected; `String` names the source.
    Up(String),
    /// Listening; the phone hasn't connected or sent yet.
    Waiting(String),
    /// A fix (GGA and RMC of the same second merged).
    Fix(Fix),
    /// Data arrives but carries no fix (sent once per change).
    NoFix(String),
    /// Can't open, lost, or quiet; retrying.
    Down(String),
}

/// Where readers send events: each tagged with the reader's generation,
/// so the engine can drop what an old reader sent after a change.
pub type GpsTx = mpsc::Sender<(u64, GpsEvt)>;

/// A running reader. Dropping it stops the reader and frees its port or
/// socket (a serial reader within half a second).
pub struct GpsTask {
    stop: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for GpsTask {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = &self.task {
            t.abort();
        }
    }
}

/// A reader's way out: its generation, the channel, and its stop flag.
struct Out {
    gen: u64,
    tx: GpsTx,
    stop: Arc<AtomicBool>,
}

impl Out {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// `Err` when the reader should stop.
    async fn send(&self, e: GpsEvt) -> Result<(), ()> {
        if self.stopped() {
            return Err(());
        }
        self.tx.send((self.gen, e)).await.map_err(|_| ())
    }

    fn blocking_send(&self, e: GpsEvt) -> Result<(), ()> {
        if self.stopped() {
            return Err(());
        }
        self.tx.blocking_send((self.gen, e)).map_err(|_| ())
    }
}

/// Start reading the configured source, events tagged `gen`. `None` when
/// the section is invalid (checked before this is called).
pub fn spawn(cfg: &GpsConfig, gen: u64, tx: GpsTx) -> Option<GpsTask> {
    let mode = cfg.mode().ok()?;
    let stop = Arc::new(AtomicBool::new(false));
    let out = Out {
        gen,
        tx,
        stop: stop.clone(),
    };
    let task = match mode {
        GpsSource::Serial { path, baud } => {
            let _ = std::thread::Builder::new()
                .name("gps".into())
                .spawn(move || serial_loop(&path, baud, &out));
            None
        }
        GpsSource::Connect(addr) => Some(tokio::spawn(async move { tcp_loop(&addr, &out).await })),
        GpsSource::Listen(addr) => {
            Some(tokio::spawn(
                async move { listen_loop(addr, false, &out).await },
            ))
        }
        GpsSource::WebSocket(addr) => {
            Some(tokio::spawn(
                async move { listen_loop(addr, true, &out).await },
            ))
        }
        GpsSource::Udp { bind, group } => {
            Some(tokio::spawn(
                async move { udp_loop(bind, group, &out).await },
            ))
        }
    };
    Some(GpsTask { stop, task })
}

/// Serial ports on this computer, with a description where the system
/// gives one ("COM9", "USB GPS (u-blox)").
pub fn serial_ports() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let what = match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    let mut w = u.product.unwrap_or_default();
                    if let Some(m) = u.manufacturer.filter(|m| !w.contains(m.as_str())) {
                        w = if w.is_empty() {
                            m
                        } else {
                            format!("{w} ({m})")
                        };
                    }
                    if w.is_empty() {
                        "USB".into()
                    } else {
                        w
                    }
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                _ => String::new(),
            };
            (p.port_name, what)
        })
        .collect();
    v.sort();
    v
}

/// This computer's IPv4 addresses that a phone can send to: the one on
/// an iPhone's Personal Hotspot (172.20.10.x) first, then the one on the
/// default route. Found by asking the OS for a route; nothing is sent.
pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for probe in ["172.20.10.1:9", "1.1.1.1:9"] {
        let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if s.connect(probe).is_err() {
            continue;
        }
        if let Ok(SocketAddr::V4(a)) = s.local_addr() {
            let ip = *a.ip();
            if !ip.is_unspecified() && !ip.is_loopback() && !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out
}

/// Bytes in, events out. Understands NMEA GGA and RMC (also inside other
/// text, such as JSON), TAIP `>RPV` reports, and JSON with lat and lon.
#[derive(Default)]
pub struct Reader {
    lines: Lines,
    last: Option<Fix>,
    /// Whether the last position report had a fix (None before any).
    fixed: Option<bool>,
    /// Lines since the last position report, and the first of them.
    unknown: u32,
    sample: String,
}

impl Reader {
    /// A byte stream (serial, TCP): lines end at CR or LF.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<GpsEvt> {
        let mut out = Vec::new();
        for line in self.lines.feed(bytes) {
            self.line(&line, &mut out);
        }
        out
    }

    /// One datagram or WebSocket message: complete in itself.
    pub fn packet(&mut self, bytes: &[u8]) -> Vec<GpsEvt> {
        let mut out = Vec::new();
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_PACKET)]);
        for line in text.split(['\r', '\n']) {
            self.line(line, &mut out);
        }
        out
    }

    fn line(&mut self, line: &str, out: &mut Vec<GpsEvt>) {
        let t = line.trim();
        if t.is_empty() {
            return;
        }
        let mut found = Vec::new();
        if t.contains(">RPV") {
            found.extend(t.split_inclusive('<').filter_map(aether_geo::parse_taip));
        } else if t.starts_with('$') {
            found.extend(aether_geo::parse_fix(t));
        } else {
            found.extend(
                aether_geo::nmea_in(t)
                    .into_iter()
                    .filter_map(aether_geo::parse_fix),
            );
            if found.is_empty() && t.starts_with('{') {
                found.extend(json_fix(t).map(Ok));
            }
        }
        if found.is_empty() {
            if self.unknown == 0 {
                self.sample = t.chars().filter(|c| !c.is_control()).take(40).collect();
            }
            self.unknown += 1;
            if self.unknown == UNKNOWN_LINES {
                self.fixed = None;
                out.push(GpsEvt::NoFix(format!(
                    "data arrives but has no position (GGA, RMC or TAIP PV); it starts \"{}\". \
                     Turn on GGA and RMC in the app",
                    self.sample
                )));
            }
            return;
        }
        self.unknown = 0;
        for r in found {
            self.take(r, out);
        }
    }

    fn take(&mut self, r: Result<Fix, GeoError>, out: &mut Vec<GpsEvt>) {
        match r {
            Ok(mut f) => {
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
            Err(GeoError::NoFix(why)) => {
                if self.fixed != Some(false) {
                    out.push(GpsEvt::NoFix(why.to_string()));
                }
                self.fixed = Some(false);
            }
            // Damaged: skipped.
            Err(_) => {}
        }
    }
}

/// A position in a JSON object: `lat`/`latitude` and `lon`/`lng`/
/// `longitude`, at the top or one object down (`{"coords": {...}}`).
fn json_fix(t: &str) -> Option<Fix> {
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    let obj = v.as_object()?;
    let pick = |o: &serde_json::Map<String, serde_json::Value>| {
        let num = |keys: &[&str]| {
            keys.iter().find_map(|k| {
                let x = o.get(*k)?;
                x.as_f64().or_else(|| x.as_str()?.trim().parse().ok())
            })
        };
        let (lat, lon) = (
            num(&["lat", "latitude"])?,
            num(&["lon", "lng", "longitude"])?,
        );
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then(|| Fix {
            lat,
            lon,
            alt_m: num(&["alt", "altitude"]),
            course_deg: num(&["course", "heading", "bearing"]).filter(|c| *c >= 0.0),
            speed_kmh: None,
            utc_secs: None,
        })
    };
    pick(obj).or_else(|| obj.values().filter_map(|x| x.as_object()).find_map(pick))
}

fn serial_loop(path: &str, baud: u32, tx: &Out) {
    loop {
        if tx.stopped() {
            return;
        }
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
                    if tx.stopped() {
                        return;
                    }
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

async fn tcp_loop(addr: &str, tx: &Out) {
    loop {
        let down = match tokio::time::timeout(QUIET, tokio::net::TcpStream::connect(addr)).await {
            Err(_) => format!("{addr}: no answer within {} s", QUIET.as_secs()),
            Ok(Err(e)) => format!("{addr}: cannot connect: {e}"),
            Ok(Ok(stream)) => match read_stream(stream, &format!("tcp {addr}"), tx).await {
                Some(d) => d,
                None => return,
            },
        };
        if tx.send(GpsEvt::Down(down)).await.is_err() {
            return;
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// Read one TCP connection until it ends. `None` when the engine has
/// gone, otherwise why the connection ended.
async fn read_stream(mut stream: tokio::net::TcpStream, name: &str, tx: &Out) -> Option<String> {
    tx.send(GpsEvt::Up(name.to_string())).await.ok()?;
    let mut reader = Reader::default();
    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout(QUIET, stream.read(&mut buf)).await {
            Err(_) => return Some(format!("{name}: no data for {} s", QUIET.as_secs())),
            Ok(Ok(0)) => return Some(format!("{name}: the app closed the connection")),
            Ok(Err(e)) => return Some(format!("{name}: {e}")),
            Ok(Ok(n)) => {
                for e in reader.feed(&buf[..n]) {
                    tx.send(e).await.ok()?;
                }
            }
        }
    }
}

/// Read one WebSocket connection until it ends; as `read_stream`. Each
/// text or binary message is read as complete lines.
async fn read_ws(stream: tokio::net::TcpStream, name: &str, tx: &Out) -> Option<String> {
    let cfg = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_PACKET))
        .max_frame_size(Some(MAX_PACKET));
    let mut ws = match tokio::time::timeout(
        QUIET,
        tokio_tungstenite::accept_async_with_config(stream, Some(cfg)),
    )
    .await
    {
        Err(_) => return Some(format!("{name}: no WebSocket handshake")),
        Ok(Err(e)) => return Some(format!("{name}: not a WebSocket connection: {e}")),
        Ok(Ok(ws)) => ws,
    };
    tx.send(GpsEvt::Up(name.to_string())).await.ok()?;
    let mut reader = Reader::default();
    loop {
        let evts = match tokio::time::timeout(QUIET, ws.next()).await {
            Err(_) => return Some(format!("{name}: no data for {} s", QUIET.as_secs())),
            Ok(None) | Ok(Some(Ok(Message::Close(_)))) => {
                return Some(format!("{name}: the app closed the connection"))
            }
            Ok(Some(Err(e))) => return Some(format!("{name}: {e}")),
            Ok(Some(Ok(Message::Text(t)))) => reader.packet(t.as_bytes()),
            Ok(Some(Ok(Message::Binary(b)))) => reader.packet(&b),
            Ok(Some(Ok(_))) => continue, // ping, pong
        };
        for e in evts {
            tx.send(e).await.ok()?;
        }
    }
}

/// Accept connections from the phone, one at a time: plain TCP, or
/// WebSocket when `ws`.
async fn listen_loop(addr: SocketAddr, ws: bool, tx: &Out) {
    let kind = if ws { "websocket" } else { "tcp" };
    let port = addr.port();
    loop {
        let l = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                let why = format!("{kind} port {port}: cannot listen: {e}");
                if tx.send(GpsEvt::Down(why)).await.is_err() {
                    return;
                }
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };
        loop {
            let wait = format!("waiting for the phone to connect to {kind} port {port}");
            if tx.send(GpsEvt::Waiting(wait)).await.is_err() {
                return;
            }
            let (stream, peer) = match l.accept().await {
                Ok(x) => x,
                Err(e) => {
                    let why = format!("{kind} port {port}: {e}");
                    if tx.send(GpsEvt::Down(why)).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(RETRY).await;
                    continue;
                }
            };
            let name = format!("{kind} from {}", peer.ip());
            let ended = if ws {
                read_ws(stream, &name, tx).await
            } else {
                read_stream(stream, &name, tx).await
            };
            let Some(why) = ended else { return };
            if tx.send(GpsEvt::Down(why)).await.is_err() {
                return;
            }
        }
    }
}

fn udp_socket(bind: SocketAddr, group: Option<Ipv4Addr>) -> std::io::Result<tokio::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::for_address(bind), Type::DGRAM, Some(Protocol::UDP))?;
    if group.is_some() {
        s.set_reuse_address(true)?;
    }
    s.bind(&bind.into())?;
    if let Some(g) = group {
        // On the default interface, and on each one a phone can reach
        // (a laptop on a hotspot may have Ethernet too).
        let mut joined = s.join_multicast_v4(&g, &Ipv4Addr::UNSPECIFIED).is_ok();
        for ip in local_ipv4() {
            joined |= s.join_multicast_v4(&g, &ip).is_ok();
        }
        if !joined {
            return Err(std::io::Error::other(format!("cannot join group {g}")));
        }
    }
    s.set_nonblocking(true)?;
    tokio::net::UdpSocket::from_std(s.into())
}

async fn udp_loop(bind: SocketAddr, group: Option<Ipv4Addr>, tx: &Out) {
    let port = bind.port();
    loop {
        let sock = match udp_socket(bind, group) {
            Ok(s) => s,
            Err(e) => {
                let why = format!("udp port {port}: cannot listen: {e}");
                if tx.send(GpsEvt::Down(why)).await.is_err() {
                    return;
                }
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };
        let wait = format!("waiting for the phone to send to udp port {port}");
        if tx.send(GpsEvt::Waiting(wait)).await.is_err() {
            return;
        }
        let mut reader = Reader::default();
        let mut from: Option<SocketAddr> = None;
        let mut buf = vec![0u8; MAX_PACKET];
        loop {
            let evts = match tokio::time::timeout(QUIET, sock.recv_from(&mut buf)).await {
                Err(_) => match from.take() {
                    Some(p) => vec![GpsEvt::Down(format!(
                        "udp from {}: no data for {} s",
                        p.ip(),
                        QUIET.as_secs()
                    ))],
                    None => continue,
                },
                // Windows reports an earlier ICMP "port unreachable" here.
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Ok(Err(e)) => {
                    let why = format!("udp port {port}: {e}");
                    if tx.send(GpsEvt::Down(why)).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(RETRY).await;
                    break;
                }
                Ok(Ok((n, peer))) => {
                    let mut v = Vec::new();
                    if from != Some(peer) {
                        from = Some(peer);
                        v.push(GpsEvt::Up(format!("udp from {}", peer.ip())));
                    }
                    v.extend(reader.packet(&buf[..n]));
                    v
                }
            };
            for e in evts {
                if tx.send(e).await.is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(body: &str) -> String {
        format!("${body}*{:02X}\r\n", aether_geo::xor_checksum(body))
    }

    fn gps_cfg(toml_text: &str) -> GpsConfig {
        toml::from_str(toml_text).unwrap()
    }

    /// A port that was free a moment ago.
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    async fn next(rx: &mut mpsc::Receiver<(u64, GpsEvt)>) -> GpsEvt {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("an event")
            .expect("open")
            .1
    }

    #[test]
    fn reader_takes_taip_json_and_wrapped_nmea() {
        let mut r = Reader::default();
        let ev = r.packet(b">RPV15714+3739438-1220384601512612;ID=1234;*7F<");
        assert!(matches!(&ev[..], [GpsEvt::Fix(f)] if (f.lat - 37.39438).abs() < 1e-9));
        let ev = r.packet(br#"{"time":1,"coords":{"latitude":33.7,"longitude":"-84.4"}}"#);
        assert!(matches!(&ev[..], [GpsEvt::Fix(f)] if f.lon == -84.4));
        let gga = mk("GPGGA,192412,3344.940,N,08423.280,W,1,08,1.0,312.4,M,-31.0,M,,");
        let ev = r.packet(format!("{{\"nmea\":\"{}\"}}", gga.trim()).as_bytes());
        assert!(matches!(&ev[..], [GpsEvt::Fix(f)] if f.alt_m == Some(312.4)));
        // Data with no position at all is described once.
        let gsv = mk("GPGSV,3,1,11");
        let ev: Vec<_> = (0..UNKNOWN_LINES * 2)
            .flat_map(|_| r.feed(gsv.as_bytes()))
            .collect();
        assert!(
            matches!(&ev[..], [GpsEvt::NoFix(w)] if w.contains("starts \"$GPGSV")),
            "{ev:?}"
        );
    }

    #[tokio::test]
    async fn the_phone_connects_or_sends_to_us() {
        let gga = mk("GPGGA,192412,3344.940,N,08423.280,W,1,08,1.0,312.4,M,-31.0,M,,");

        // GPS2IP "TCP Client": the phone connects to us.
        let port = free_port();
        let (tx, mut rx) = mpsc::channel(16);
        let _task = spawn(&gps_cfg(&format!("listen = \"127.0.0.1:{port}\"")), 1, tx);
        assert!(matches!(next(&mut rx).await, GpsEvt::Waiting(w) if w.contains(&port.to_string())));
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut s, gga.as_bytes())
            .await
            .unwrap();
        assert_eq!(next(&mut rx).await, GpsEvt::Up("tcp from 127.0.0.1".into()));
        assert!(matches!(next(&mut rx).await, GpsEvt::Fix(_)));
        drop(s);
        assert!(matches!(next(&mut rx).await, GpsEvt::Down(w) if w.contains("closed")));
        assert!(matches!(next(&mut rx).await, GpsEvt::Waiting(_)));

        // GPS2IP "UDP Client": datagrams, each complete.
        let port = free_port();
        let (tx, mut rx) = mpsc::channel(16);
        let _task = spawn(&gps_cfg(&format!("udp = \"127.0.0.1:{port}\"")), 1, tx);
        assert!(matches!(next(&mut rx).await, GpsEvt::Waiting(_)));
        let u = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        u.send_to(gga.trim().as_bytes(), ("127.0.0.1", port))
            .await
            .unwrap();
        assert_eq!(next(&mut rx).await, GpsEvt::Up("udp from 127.0.0.1".into()));
        assert!(matches!(next(&mut rx).await, GpsEvt::Fix(_)));

        // GPS2IP "WebSocket": the phone connects to ws://us:port/.
        let port = free_port();
        let (tx, mut rx) = mpsc::channel(16);
        let _task = spawn(
            &gps_cfg(&format!("websocket = \"127.0.0.1:{port}\"")),
            1,
            tx,
        );
        assert!(matches!(next(&mut rx).await, GpsEvt::Waiting(_)));
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/gps"))
            .await
            .unwrap();
        futures_util::SinkExt::send(&mut ws, Message::text(gga.trim()))
            .await
            .unwrap();
        assert_eq!(
            next(&mut rx).await,
            GpsEvt::Up("websocket from 127.0.0.1".into())
        );
        assert!(matches!(next(&mut rx).await, GpsEvt::Fix(_)));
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
    async fn dropping_the_task_frees_the_port_for_the_next_reader() {
        let port = free_port();
        let cfg = gps_cfg(&format!("listen = \"127.0.0.1:{port}\""));
        let (tx, mut rx) = mpsc::channel(16);
        let first = spawn(&cfg, 1, tx.clone());
        assert!(matches!(next(&mut rx).await, GpsEvt::Waiting(_)));
        drop(first);
        let _second = spawn(&cfg, 2, tx);
        // The new reader listens (perhaps after one retry), tagged 2.
        loop {
            let (gen, e) = tokio::time::timeout(Duration::from_secs(8), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(gen, 2, "{e:?}");
            if matches!(e, GpsEvt::Waiting(_)) {
                break;
            }
        }
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok());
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
        let _task = spawn(&gps_cfg(&format!("tcp = \"{addr}\"")), 1, tx);
        assert_eq!(next(&mut rx).await, GpsEvt::Up(format!("tcp {addr}")));
        let GpsEvt::Fix(f) = next(&mut rx).await else {
            panic!("no fix")
        };
        assert!((f.lat - (33.0 + 44.94 / 60.0)).abs() < 1e-6);
        let GpsEvt::Down(why) = next(&mut rx).await else {
            panic!("no down")
        };
        assert!(why.contains("closed"), "{why}");
    }
}
