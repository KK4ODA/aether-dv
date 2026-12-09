//! Packet port (design note 14 §2, note 11 §3): D-RATS traffic over an
//! FM radio through a sound modem or TNC, as AX.25 UI frames, spoken to
//! the modem in KISS (over TCP or a serial port) or AGWPE (over TCP).
//!
//! Sending: each scheduler item goes as UI frames from our call sign to
//! `DRATS`, control 03, PID F0, at most [`MAX_INFO`] bytes each. Keying is
//! the modem's. Receiving: each UI frame's information field goes to a
//! decoder kept per source call sign; a KISS frame that is not AX.25 (what
//! D-RATS's plain TNC port writes) to a decoder of its own.

use std::collections::HashMap;

use super::*;

/// AX.25's default maximum information field (N1).
pub const MAX_INFO: usize = 256;
/// The AX.25 destination D-RATS's TNC-AX25 port uses (note 11 §1).
pub const DEST: &str = "DRATS";
/// The decoder key for KISS frames that are not AX.25.
const RAW: &str = "";

// ---- AX.25 ------------------------------------------------------------

/// A call sign as AX.25 address bytes: six characters padded with spaces,
/// each shifted left one bit, then the SSID byte. `None` for a call sign
/// AX.25 cannot carry (over 6 characters, or an SSID over 15).
pub fn ax25_addr(call: &str, last: bool, command: bool) -> Option<[u8; 7]> {
    let call = call.trim().to_ascii_uppercase();
    let (base, ssid) = match call.split_once('-') {
        Some((b, s)) => (b.to_string(), s.parse::<u8>().ok()?),
        None => (call.clone(), 0),
    };
    if base.is_empty()
        || base.len() > 6
        || ssid > 15
        || !base.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut a = [b' ' << 1; 7];
    for (i, c) in base.bytes().enumerate() {
        a[i] = c << 1;
    }
    a[6] = 0x60 | (ssid << 1) | u8::from(last) | if command { 0x80 } else { 0 };
    Some(a)
}

fn ax25_call(a: &[u8]) -> String {
    let base: String = a[..6]
        .iter()
        .map(|&b| (b >> 1) as char)
        .collect::<String>()
        .trim_end()
        .to_string();
    let ssid = (a[6] >> 1) & 0x0F;
    if ssid == 0 {
        base
    } else {
        format!("{base}-{ssid}")
    }
}

/// A UI frame (no flags, no FCS: the modem adds them).
pub fn ui_frame(src: &str, dst: &str, digis: &[String], info: &[u8]) -> Option<Vec<u8>> {
    let mut f = Vec::with_capacity(16 + 7 * digis.len() + info.len());
    f.extend(ax25_addr(dst, false, true)?);
    f.extend(ax25_addr(src, digis.is_empty(), false)?);
    for (i, d) in digis.iter().enumerate() {
        f.extend(ax25_addr(d, i + 1 == digis.len(), false)?);
    }
    f.extend([0x03, 0xF0]);
    f.extend(info);
    Some(f)
}

/// The source call sign and information field of a UI frame; `None` for
/// anything else (not AX.25, or another frame type).
pub fn parse_ui(f: &[u8]) -> Option<(String, &[u8])> {
    let mut i = 0;
    let mut addrs = Vec::new();
    loop {
        let a = f.get(i..i + 7)?;
        addrs.push(a);
        i += 7;
        if a[6] & 1 == 1 {
            break;
        }
        if addrs.len() > 10 {
            return None;
        }
    }
    if addrs.len() < 2 || addrs.iter().any(|a| a[..6].iter().any(|&b| b & 1 == 1)) {
        return None;
    }
    let control = *f.get(i)?;
    if control & 0xEF != 0x03 {
        return None;
    }
    let pid = *f.get(i + 1)?;
    if pid != 0xF0 {
        return None;
    }
    Some((ax25_call(addrs[1]), &f[i + 2..]))
}

// ---- KISS ---------------------------------------------------------------

const FEND: u8 = 0xC0;
const FESC: u8 = 0xDB;
const TFEND: u8 = 0xDC;
const TFESC: u8 = 0xDD;

/// One KISS frame of `kind` (0 data, 1 TXDELAY…) on TNC port 0.
pub fn kiss_frame(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.push(FEND);
    out.push(kind & 0x0F);
    for &b in data {
        match b {
            FEND => out.extend([FESC, TFEND]),
            FESC => out.extend([FESC, TFESC]),
            b => out.push(b),
        }
    }
    out.push(FEND);
    out
}

/// Splits a KISS byte stream into data frames.
#[derive(Default)]
pub struct KissDecoder {
    buf: Vec<u8>,
    esc: bool,
    inside: bool,
}

impl KissDecoder {
    /// The data frames (type 0, any TNC port) completed by `bytes`.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for &b in bytes {
            match b {
                FEND => {
                    if self.inside && self.buf.len() > 1 && self.buf[0] & 0x0F == 0 {
                        out.push(self.buf[1..].to_vec());
                    }
                    self.buf.clear();
                    self.esc = false;
                    self.inside = true;
                }
                FESC if self.inside => self.esc = true,
                b if self.inside => {
                    let b = match (self.esc, b) {
                        (true, TFEND) => FEND,
                        (true, TFESC) => FESC,
                        (_, b) => b,
                    };
                    self.esc = false;
                    if self.buf.len() < 4096 {
                        self.buf.push(b);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

// ---- AGWPE ----------------------------------------------------------------

/// AGWPE frame header length (SV2AGW's TCP/IP API).
const AGW_HEADER: usize = 36;

/// An AGWPE frame: `kind` on radio `port`, with `data`.
pub fn agw_frame(port: u8, kind: u8, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0u8; AGW_HEADER];
    f[0] = port;
    f[4] = kind;
    f[28..32].copy_from_slice(&(data.len() as u32).to_le_bytes());
    f.extend(data);
    f
}

/// A raw AX.25 frame to send through AGWPE: kind `K`, data the port byte
/// (`port << 4`) then the frame without its FCS (Direwolf `server.c`).
pub fn agw_raw(port: u8, ax25: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(ax25.len() + 1);
    d.push(port << 4);
    d.extend(ax25);
    agw_frame(port, b'K', &d)
}

/// Splits an AGWPE byte stream into frames.
#[derive(Default)]
pub struct AgwDecoder {
    buf: Vec<u8>,
}

impl AgwDecoder {
    /// The (port, kind, data) of each frame completed by `bytes`. `Err` if
    /// a header announces an impossible length (not an AGWPE server).
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<(u8, u8, Vec<u8>)>, String> {
        self.buf.extend(bytes);
        let mut out = Vec::new();
        while self.buf.len() >= AGW_HEADER {
            let len = u32::from_le_bytes(self.buf[28..32].try_into().expect("4 bytes")) as usize;
            if len > 1 << 16 {
                return Err(format!(
                    "an AGWPE frame of {len} bytes: is this an AGWPE port?"
                ));
            }
            if self.buf.len() < AGW_HEADER + len {
                break;
            }
            let data = self.buf[AGW_HEADER..AGW_HEADER + len].to_vec();
            out.push((self.buf[0], self.buf[4], data));
            self.buf.drain(..AGW_HEADER + len);
        }
        Ok(out)
    }
}

// ---- the port ---------------------------------------------------------------

/// How the port reaches its modem.
#[derive(Debug, Clone, PartialEq)]
pub enum Transport {
    KissTcp { host: String, port: u16 },
    KissSerial { path: String, baud: u32 },
    AgwTcp { host: String, port: u16, radio: u8 },
}

impl Transport {
    pub fn describe(&self) -> String {
        match self {
            Transport::KissTcp { host, port } => format!("KISS on {host}:{port}"),
            Transport::KissSerial { path, baud } => format!("KISS on {path} @ {baud}"),
            Transport::AgwTcp { host, port, radio } => {
                format!("AGWPE on {host}:{port}, radio port {}", radio + 1)
            }
        }
    }
}

pub struct PacketParams {
    pub tap: Tap,
    pub name: String,
    pub callsign: String,
    pub transport: Transport,
    pub digipeaters: Vec<String>,
    /// KISS TXDELAY to send at connect, in ms (`None`: leave the TNC's).
    pub txdelay_ms: Option<u32>,
    pub profile: ModeProfile,
    pub link: LinkMode,
}

/// The scheduler profile for a modem: placeholders until measured
/// (note 14 §2, validation PP-2).
pub fn packet_profile(modem: &str, repeater: bool) -> ModeProfile {
    let base = ModeProfile {
        name: if modem == "g3ruh9600" {
            "g3ruh9600"
        } else {
            "afsk1200"
        },
        payload_rate_bps: if modem == "g3ruh9600" { 800 } else { 100 },
        keyup_ms: 400,
        tail_ms: 100,
        max_burst_bytes: if modem == "g3ruh9600" { 8_000 } else { 2_000 },
        piece_gap_ms: 0,
        ..ModeProfile::dv_slow_placeholder()
    };
    base.for_path(
        if repeater {
            PathPreset::Repeater
        } else {
            PathPreset::Direct
        },
        false,
    )
}

/// Bytes from the modem, or the link lost.
enum Link {
    Rx(Vec<u8>),
    Lost(String),
}

/// The connection to the modem: a writer, and a task or thread that reads.
struct Conn {
    write: mpsc::Sender<Vec<u8>>,
    read: mpsc::Receiver<Link>,
}

async fn open(t: &Transport) -> Result<Conn, String> {
    let (wtx, mut wrx) = mpsc::channel::<Vec<u8>>(256);
    let (rtx, rrx) = mpsc::channel::<Link>(256);
    match t {
        Transport::KissTcp { host, port } | Transport::AgwTcp { host, port, .. } => {
            let s = tokio::time::timeout(
                Duration::from_secs(10),
                TcpStream::connect((host.as_str(), *port)),
            )
            .await
            .map_err(|_| "connect timed out".to_string())?
            .map_err(|e| e.to_string())?;
            let _ = s.set_nodelay(true);
            let (mut r, mut w) = s.into_split();
            let lost = rtx.clone();
            tokio::spawn(async move {
                while let Some(b) = wrx.recv().await {
                    if let Err(e) = w.write_all(&b).await {
                        let _ = lost.send(Link::Lost(format!("write failed: {e}"))).await;
                        return;
                    }
                }
            });
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                loop {
                    match r.read(&mut buf).await {
                        Ok(0) => {
                            let _ = rtx
                                .send(Link::Lost("the modem closed the connection".into()))
                                .await;
                            return;
                        }
                        Ok(n) => {
                            if rtx.send(Link::Rx(buf[..n].to_vec())).await.is_err() {
                                return;
                            }
                        }
                        Err(e) => {
                            let _ = rtx.send(Link::Lost(e.to_string())).await;
                            return;
                        }
                    }
                }
            });
        }
        Transport::KissSerial { path, baud } => {
            let (path, baud) = (path.clone(), *baud);
            let port = tokio::task::spawn_blocking(move || {
                serialport::new(&path, baud)
                    .timeout(READ_POLL)
                    .flow_control(serialport::FlowControl::None)
                    .open()
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            // One thread takes turns reading and writing, as SerialIo does
            // (Windows runs one call at a time on a COM handle).
            std::thread::spawn(move || {
                let mut port = port;
                let mut buf = [0u8; 1024];
                loop {
                    while let Ok(b) = wrx.try_recv() {
                        if let Err(e) = port.write_all(&b).and_then(|_| port.flush()) {
                            let _ = rtx.blocking_send(Link::Lost(format!("write failed: {e}")));
                            return;
                        }
                    }
                    if wrx.is_closed() {
                        return;
                    }
                    match port.read(&mut buf) {
                        Ok(0) => {}
                        Ok(n) => {
                            if rtx.blocking_send(Link::Rx(buf[..n].to_vec())).is_err() {
                                return;
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                            ) => {}
                        Err(e) => {
                            let _ = rtx.blocking_send(Link::Lost(e.to_string()));
                            return;
                        }
                    }
                }
            });
        }
    }
    Ok(Conn {
        write: wtx,
        read: rrx,
    })
}

/// The decoders for one source: plain D-RATS frames and error-corrected
/// packets.
struct Source {
    deframer: Deframer,
    ecc: aether_fec::Decoder,
}

impl Source {
    fn new() -> Source {
        Source {
            deframer: Deframer::default(),
            ecc: aether_fec::Decoder::new(&aether_fec::Params::DEFAULT),
        }
    }
}

/// Most sources decoded at once; the least recently heard goes first.
const MAX_SOURCES: usize = 64;

pub async fn run_packet(
    p: PacketParams,
    mut cmd: mpsc::Receiver<PortCmd>,
    evt: mpsc::Sender<PortEvt>,
) {
    let epoch = Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    let mut persist = Persist {
        route_hold: false,
        fresh_until: 0,
        pause: None,
        sense: ChannelSense::default(),
        infer: VoiceInference::default(),
        preset: PathPreset::Direct,
    };
    let mut link = p.link;
    let mut next_item = 1u64;
    let mut tokens: HashMap<u64, i64> = HashMap::new();
    let mut last_report: Option<SchedReport> = None;
    let is_agw = matches!(p.transport, Transport::AgwTcp { .. });
    let agw_radio = match p.transport {
        Transport::AgwTcp { radio, .. } => radio,
        _ => 0,
    };
    if ui_frame(&p.callsign, DEST, &p.digipeaters, &[]).is_none() {
        let _ = evt
            .send(PortEvt::State {
                port: p.name.clone(),
                state: "absent",
                detail: Some(format!(
                    "AX.25 cannot carry the call sign {} or a digipeater: at most 6 letters and digits, and an SSID of 0 to 15",
                    p.callsign
                )),
            })
            .await;
        // Refuse every send, honestly, until the engine stops.
        while let Some(c) = cmd.recv().await {
            if let PortCmd::Send { token: Some(t), .. } = c {
                let _ = evt
                    .send(PortEvt::NotTransmitted {
                        port: p.name.clone(),
                        token: t,
                        reason: "the call sign does not fit AX.25".into(),
                    })
                    .await;
            }
        }
        return;
    }
    loop {
        let mut conn = match open(&p.transport).await {
            Ok(c) => c,
            Err(e) => {
                let _ = evt
                    .send(PortEvt::State {
                        port: p.name.clone(),
                        state: "absent",
                        detail: Some(format!("{}: {e}", p.transport.describe())),
                    })
                    .await;
                while let Ok(c) = cmd.try_recv() {
                    match c {
                        PortCmd::Send { token: Some(t), .. } => {
                            let _ = evt
                                .send(PortEvt::NotTransmitted {
                                    port: p.name.clone(),
                                    token: t,
                                    reason: "the modem is not connected".into(),
                                })
                                .await;
                        }
                        PortCmd::Link(m) => link = m,
                        other => {
                            persist.apply(&other, now(), None, &p.tap);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        // Set up the modem: raw frames on (AGWPE), TXDELAY (KISS).
        if is_agw {
            let _ = conn.write.send(agw_frame(agw_radio, b'k', &[])).await;
        } else if let Some(ms) = p.txdelay_ms {
            let _ = conn
                .write
                .send(kiss_frame(1, &[(ms / 10).min(255) as u8]))
                .await;
        }
        let _ = evt
            .send(PortEvt::State {
                port: p.name.clone(),
                state: "ready",
                detail: Some(p.transport.describe()),
            })
            .await;
        p.tap
            .note(&format!("connected: {}", p.transport.describe()));
        let mut sched = Scheduler::new(p.profile.clone(), epoch.elapsed().as_nanos() as u64);
        persist.restore(&mut sched, now());
        let mut sources: HashMap<String, (Source, u64)> = HashMap::new();
        let mut kiss = KissDecoder::default();
        let mut agw = AgwDecoder::default();
        let lost: String = loop {
            // Late error-corrected frames, and whether to wait for the
            // rest of another station's frame.
            let mut out = Vec::new();
            let mut until: Option<u64> = None;
            for (src, _) in sources.values_mut() {
                let late = src.ecc.tick(now() as i64);
                if !late.is_empty() {
                    deliver_ecc(&p.name, &src.ecc, late, &p.tap, &mut out);
                }
                if let Some(t) = src
                    .ecc
                    .incoming_until(now() as i64, INCOMING_WAIT_MS as i64)
                {
                    until = Some(until.map_or(t as u64, |u: u64| u.max(t as u64)));
                }
            }
            sched.set_incoming(until, now());
            if !out.is_empty() {
                sched.on_frame(now());
                if !emit(&evt, out).await {
                    return;
                }
            }
            if let Some(burst) = sched.poll(now()) {
                let ids: Vec<u64> = burst.items.iter().map(|i| i.id).collect();
                let len = burst.bytes.len();
                let air = sched.profile().air_ms(len);
                p.tap.event(
                    "burst",
                    serde_json::json!({ "bytes": len, "frames": burst.items.len(), "airEstMs": air }),
                );
                p.tap.tx(&burst.bytes);
                let mut failed = false;
                for item in &burst.items {
                    for chunk in item.bytes.chunks(MAX_INFO) {
                        let f = ui_frame(&p.callsign, DEST, &p.digipeaters, chunk)
                            .expect("checked at start");
                        let wire = if is_agw {
                            agw_raw(agw_radio, &f)
                        } else {
                            kiss_frame(0, &f)
                        };
                        if conn.write.send(wire).await.is_err() {
                            failed = true;
                        }
                    }
                }
                if failed {
                    break "writer stopped".to_string();
                }
                // The modem took the frames at once: the engine holds transfer
                // timers from Burst to Written, so both are sent.
                let ev = vec![
                    PortEvt::Burst {
                        port: p.name.clone(),
                        bytes: len,
                        air_ms: air,
                    },
                    PortEvt::Written {
                        port: p.name.clone(),
                        blocked_ms: 0,
                        last_air_ms: air,
                    },
                ];
                if !emit(&evt, ev).await {
                    return;
                }
                sched.on_port_accepted_tail(now(), len);
                // The modem queues the frames and keys when the channel is
                // clear: transmitted once the estimated air time is over.
                for id in ids {
                    let Some(t) = tokens.remove(&id) else {
                        continue;
                    };
                    if !tokens.values().any(|&v| v == t) {
                        let (evt, name) = (evt.clone(), p.name.clone());
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(air)).await;
                            let _ = evt
                                .send(PortEvt::Transmitted {
                                    port: name,
                                    token: t,
                                })
                                .await;
                        });
                    }
                }
            }
            let r = report(&mut sched, now(), unix_ms(), &persist);
            if last_report.as_ref() != Some(&r) {
                last_report = Some(r.clone());
                if evt
                    .send(PortEvt::Sched {
                        port: p.name.clone(),
                        report: r,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let wake = sched
                .next_deadline()
                .map(|ms| epoch + Duration::from_millis(ms))
                .unwrap_or_else(|| Instant::now() + Duration::from_millis(250))
                .min(Instant::now() + Duration::from_secs(1));
            tokio::select! {
                l = conn.read.recv() => match l {
                    None => break "the modem connection stopped".to_string(),
                    Some(Link::Lost(e)) => break e,
                    Some(Link::Rx(b)) => {
                        p.tap.rx(&b);
                        let frames: Vec<Vec<u8>> = if is_agw {
                            match agw.feed(&b) {
                                Ok(fs) => fs
                                    .into_iter()
                                    .filter(|(port, kind, d)| *kind == b'K' && *port == agw_radio && !d.is_empty())
                                    .map(|(_, _, d)| d[1..].to_vec())
                                    .collect(),
                                Err(e) => break e,
                            }
                        } else {
                            kiss.feed(&b)
                        };
                        let t = now();
                        if !frames.is_empty() {
                            sched.on_rx(t);
                        }
                        let mut out = Vec::new();
                        for f in frames {
                            let (src, info) = match parse_ui(&f) {
                                Some((src, info)) => (src, info.to_vec()),
                                None => (RAW.to_string(), f),
                            };
                            // Our own frames, repeated by a digipeater.
                            if src.eq_ignore_ascii_case(&p.callsign) {
                                continue;
                            }
                            if !sources.contains_key(&src) && sources.len() >= MAX_SOURCES {
                                if let Some(old) = sources.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone()) {
                                    sources.remove(&old);
                                }
                            }
                            let (s, at) = sources.entry(src).or_insert_with(|| (Source::new(), t));
                            *at = t;
                            deliver(&p.name, &mut s.deframer, &info, &mut out);
                            let fixed = s.ecc.feed(&info, t as i64);
                            deliver_ecc(&p.name, &s.ecc, fixed, &p.tap, &mut out);
                        }
                        if out.iter().any(|e| matches!(e, PortEvt::Frame { .. })) {
                            sched.on_frame(t);
                        }
                        if !emit(&evt, out).await { return; }
                    }
                },
                c = cmd.recv() => match c {
                    None => return,
                    Some(PortCmd::Send { bytes, priority, token, link: force, receipts }) => {
                        let items = match force.unwrap_or(link) {
                            LinkMode::Ecc => match ecc_items(&bytes, Some(MAX_INFO), &receipts) {
                                Some((items, _)) => items,
                                None => {
                                    p.tap.note("frame sent as D-RATS: not one envelope, or too big to error-correct");
                                    vec![bytes]
                                }
                            },
                            LinkMode::Drats => vec![bytes],
                        };
                        for bytes in items {
                            let id = next_item;
                            next_item += 1;
                            if let Some(t) = token { tokens.insert(id, t); }
                            sched.enqueue(priority, Item { id, bytes });
                        }
                    }
                    Some(PortCmd::Link(m)) => {
                        link = m;
                        p.tap.event("link", serde_json::json!({ "mode": m.as_str() }));
                    }
                    Some(PortCmd::Withdraw { token }) => {
                        let ids: Vec<u64> = tokens.iter().filter(|(_, &t)| t == token).map(|(&id, _)| id).collect();
                        let taken = ids.iter().filter(|&&id| sched.withdraw(id)).count();
                        if taken > 0 {
                            tokens.retain(|_, t| *t != token);
                            let ev = PortEvt::NotTransmitted { port: p.name.clone(), token, reason: "cancelled".into() };
                            if !emit(&evt, vec![ev]).await { return; }
                        }
                    }
                    Some(other) => {
                        persist.apply(&other, now(), Some(&mut sched), &p.tap);
                    }
                },
                _ = tokio::time::sleep_until(wake.into()) => {}
            }
        };
        p.tap.note(&format!("lost: {lost}"));
        let failed = sched.on_link_down();
        let mut out = vec![PortEvt::State {
            port: p.name.clone(),
            state: "lost",
            detail: Some(lost),
        }];
        for item in failed {
            let Some(t) = tokens.remove(&item.id) else {
                continue;
            };
            tokens.retain(|_, v| *v != t);
            out.push(PortEvt::NotTransmitted {
                port: p.name.clone(),
                token: t,
                reason: "the modem disconnected".into(),
            });
        }
        if !emit(&evt, out).await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_frames_round_trip_with_digipeaters_and_ssids() {
        let f = ui_frame("KK4ODA-1", DEST, &["N4ABC-2".into()], b"hello").unwrap();
        assert_eq!(f.len(), 7 * 3 + 2 + 5);
        // Destination DRATS, command bit set; last address bit on the digi.
        assert_eq!(
            &f[..6],
            &[
                b'D' << 1,
                b'R' << 1,
                b'A' << 1,
                b'T' << 1,
                b'S' << 1,
                b' ' << 1
            ]
        );
        assert_eq!(f[6], 0xE0);
        assert_eq!(f[13] & 1, 0);
        assert_eq!(f[20] & 1, 1);
        let (src, info) = parse_ui(&f).unwrap();
        assert_eq!((src.as_str(), info), ("KK4ODA-1", &b"hello"[..]));
        // Not UI, or not AX.25 at all.
        let mut i_frame = f.clone();
        i_frame[21] = 0x00;
        assert!(parse_ui(&i_frame).is_none());
        assert!(parse_ui(b"[SOB]not ax25[EOB]").is_none());
        assert!(ax25_addr("TOOLONGCALL", true, false).is_none());
        assert!(ax25_addr("KK4ODA-16", true, false).is_none());
    }

    #[test]
    fn kiss_escapes_and_splits_frames() {
        let data = [1, FEND, 2, FESC, 3];
        let wire = [
            kiss_frame(0, &data),
            kiss_frame(1, &[30]),
            kiss_frame(0, b"x"),
        ]
        .concat();
        assert_eq!(&wire[..8], &[FEND, 0, 1, FESC, TFEND, 2, FESC, TFESC]);
        let mut d = KissDecoder::default();
        // In two pieces, split inside an escape.
        let (a, b) = wire.split_at(4);
        let mut got = d.feed(a);
        got.extend(d.feed(b));
        assert_eq!(got, vec![data.to_vec(), b"x".to_vec()]);
    }

    #[test]
    fn agwpe_raw_frames_carry_the_port_byte() {
        let f = agw_raw(1, b"ax25");
        assert_eq!(f.len(), 36 + 5);
        assert_eq!((f[0], f[4], f[36]), (1, b'K', 0x10));
        let mut d = AgwDecoder::default();
        assert!(d.feed(&f[..20]).unwrap().is_empty());
        let got = d.feed(&f[20..]).unwrap();
        assert_eq!(got, vec![(1, b'K', [&[0x10u8][..], b"ax25"].concat())]);
        let mut bad = agw_frame(0, b'K', b"");
        bad[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(AgwDecoder::default().feed(&bad).is_err());
    }
}
