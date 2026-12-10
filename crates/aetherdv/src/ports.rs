//! Port drivers: ratflector (TCP, full duplex) and serial radio (half duplex
//! through the SM-2 scheduler). Each driver owns its link and talks to the
//! engine through channels; neither ever claims delivery.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use aether_ddt2::{Deframer, Event, Frame};
use aether_link::channel::{Busy, ChannelSense, Source, VoiceInference};
use aether_link::scheduler::{Item, ModeProfile, PathPreset, Priority, Scheduler, Status};

use crate::capture::Tap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

pub mod packet;
pub mod rpmi;
pub mod text;

/// Commands to a port (from the engine, and from the radio's CI-V session).
#[derive(Debug)]
pub enum PortCmd {
    /// Send one enveloped DDT2 frame. `token` identifies it in later events.
    Send {
        bytes: Vec<u8>,
        priority: Priority,
        token: Option<i64>,
        /// Send in this form whatever the port's setting (chat receipts
        /// always go error-corrected).
        link: Option<LinkMode>,
        /// Chat receipts (`seq`s) for the frame's addressee, carried in
        /// front of the frame when it goes error-corrected
        /// ([`with_receipts`]).
        receipts: Vec<u16>,
    },
    /// A channel-sense source reports the channel (`None` = clear).
    Channel {
        source: Source,
        busy: Option<Busy>,
    },
    /// The channel-sense sources that work on this radio now.
    Sources(Vec<Source>),
    /// Route guard: hold (`true`) or release the port.
    RouteHold(bool),
    /// Operator pause: indefinitely (`None`) or for a number of ms.
    Pause(Option<u64>),
    Resume,
    /// Take back a queued frame (`token` from `Send`) if it hasn't been
    /// written yet; answered with `NotTransmitted { reason: "cancelled" }`.
    Withdraw {
        token: i64,
    },
    /// Most bytes written per over (DV slow data); takes effect from the
    /// next burst.
    PieceBytes(usize),
    /// How frames go on the air from the next `Send` (radio ports).
    Link(LinkMode),
    /// Courtesy preset for a new route (the operator chose another
    /// repeater or scope); the `[port.route]` tuning still applies.
    Preset(PathPreset),
    /// Text for a text port to transmit as it is (an flmsg ICS-213);
    /// answered with `TextSent` naming `id`. Other ports ignore it.
    Text {
        id: String,
        text: String,
    },
}

/// How a radio port puts frames on the air. Received frames are decoded
/// in both forms whatever the setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMode {
    /// Error-correcting packets (`aether-fec`, ADR 0010): frames survive
    /// bit errors and dropped slow-data blocks, at about five times the
    /// air time. Only Aether DV decodes them (not 0.3.7 or earlier).
    Ecc,
    /// D-RATS envelopes as they are, readable by any D-RATS station.
    Drats,
}

impl LinkMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkMode::Ecc => "ecc",
            LinkMode::Drats => "drats",
        }
    }

    pub fn parse(s: &str) -> Option<LinkMode> {
        match s {
            "ecc" => Some(LinkMode::Ecc),
            "drats" => Some(LinkMode::Drats),
            _ => None,
        }
    }
}

/// Items to queue for one error-corrected frame, and the frame's packet
/// group (tag, data packet count).
pub type EccItems = (Vec<Vec<u8>>, (u8, usize));

/// First byte of an error-corrected frame that carries chat receipts in
/// front of a DDT2 frame (ADR-0011). DDT2 frames start with 0xDD or 0x22.
pub const RECEIPTS_MAGIC: u8 = 0xAE;
const RECEIPTS_VERSION: u8 = 1;
/// Most receipts carried in one frame.
pub const MAX_RECEIPTS: usize = 32;

/// DDT2 frame `raw` with receipt `seqs` (at most [`MAX_RECEIPTS`]) in
/// front: magic, version, count, the `seq`s (big-endian u16), the frame.
/// The receipts are from the frame's sender to its addressee.
pub fn with_receipts(seqs: &[u16], raw: &[u8]) -> Vec<u8> {
    let seqs = &seqs[..seqs.len().min(MAX_RECEIPTS)];
    let mut out = vec![RECEIPTS_MAGIC, RECEIPTS_VERSION, seqs.len() as u8];
    for s in seqs {
        out.extend(s.to_be_bytes());
    }
    out.extend(raw);
    out
}

/// The receipts and the DDT2 frame in an error-corrected frame; no
/// receipts for a plain DDT2 frame. `None` if it is malformed or of a
/// later version.
pub fn split_receipts(raw: &[u8]) -> Option<(Vec<u16>, &[u8])> {
    let [RECEIPTS_MAGIC, rest @ ..] = raw else {
        return Some((Vec::new(), raw));
    };
    let [RECEIPTS_VERSION, n, rest @ ..] = rest else {
        return None;
    };
    let n = *n as usize;
    if rest.len() < 2 * n {
        return None;
    }
    let (seqs, frame) = rest.split_at(2 * n);
    let seqs = seqs
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    Some((seqs, frame))
}

/// Re-encode one D-RATS envelope as error-correcting packets, grouped into
/// items of whole packets of at most `cap` bytes (one radio piece each),
/// with the frame's packet group ([`aether_fec::group`]). `receipts`, if
/// any, go in front of the frame ([`with_receipts`]).
/// `None` if `wire` isn't one envelope or its frame is too big.
pub fn ecc_items(wire: &[u8], cap: Option<usize>, receipts: &[u16]) -> Option<EccItems> {
    let body = wire
        .strip_prefix(&aether_ddt2::envelope::SOB[..])?
        .strip_suffix(&aether_ddt2::envelope::EOB[..])?;
    let mut raw = aether_ddt2::yenc::decode(body).ok()?;
    if !receipts.is_empty() {
        raw = with_receipts(receipts, &raw);
    }
    let p = aether_fec::Params::DEFAULT;
    if raw.len() > aether_fec::max_frame(&p) {
        return None;
    }
    let mut out: Vec<Vec<u8>> = Vec::new();
    for pkt in aether_fec::encode_packets(&raw, &p) {
        match out.last_mut() {
            Some(last) if cap.is_none_or(|c| last.len() + pkt.len() <= c) => last.extend(pkt),
            _ => out.push(pkt),
        }
    }
    Some((out, aether_fec::group(&raw, &p)))
}

/// Shortest wait for the rest of another station's error-corrected frame
/// after its last packet arrived. With the 0.4 s direct gap, the next over
/// arrived 1 to 2.3 s after the last (2026-12-08). This was 30 s while
/// Windows held the writes of 0.3.14 and earlier for 14 to 134 s; then a
/// receipt waited 30 s each time the sender's last over was lost.
pub const INCOMING_WAIT_MS: u64 = 6_000;

/// Added to a port's own gap between overs ([`incoming_wait_ms`]). The next
/// over's first packet arrives about the gap plus 0.5 s after the last
/// over's final packet; the rest is for key-up delays that differ between
/// the two overs (TM-D750: 1.2 to 1.5 s, once 8.7 s).
pub const INCOMING_SLACK_MS: u64 = 2_500;

/// How long a port waits for the rest of another station's frame: the gap
/// it leaves between its own overs plus [`INCOMING_SLACK_MS`], at least
/// [`INCOMING_WAIT_MS`]. A receiver can't know the sender's gap, so it
/// assumes its own. On 2026-12-10 the TM-D750 sent with
/// `piece_gap_ms = 6000` and the IC-9700 with the 3.5 s default: the
/// IC-9700 sent its receipt 6.0 s after the line's first over, as the
/// D750 keyed its second, and the D750 never decoded the receipt.
pub fn incoming_wait_ms(piece_gap_ms: u64) -> u64 {
    INCOMING_WAIT_MS.max(piece_gap_ms.saturating_add(INCOMING_SLACK_MS))
}

/// Frames the error-correcting decoder completed, as port events.
fn deliver_ecc(
    port: &str,
    d: &aether_fec::Decoder,
    frames: Vec<Vec<u8>>,
    tap: &Tap,
    out: &mut Vec<PortEvt>,
) {
    for raw in frames {
        let s = d.stats;
        tap.event(
            "ecc_frame",
            serde_json::json!({
                "bytes": raw.len(), "packets": s.packets, "corrected": s.corrected,
                "restored": s.restored, "frames": s.frames, "withParity": s.rebuilt_with_parity,
            }),
        );
        let Some((seqs, raw)) = split_receipts(&raw) else {
            tap.note("error-corrected frame with receipts did not parse");
            continue;
        };
        match Frame::decode(raw) {
            Ok(frame) => {
                if let Some((&first, rest)) = seqs.split_first() {
                    // One receipt frame, as if sent on its own.
                    let more: Vec<u8> = rest.iter().flat_map(|s| s.to_be_bytes()).collect();
                    let receipt = Frame::new(
                        first,
                        aether_ddt2::session::id::CHAT,
                        aether_ddt2::session::chat::RECEIPT,
                        &String::from_utf8_lossy(&frame.src),
                        &String::from_utf8_lossy(&frame.dst),
                        more,
                    );
                    out.push(PortEvt::Frame {
                        port: port.into(),
                        frame: receipt,
                        ecc: true,
                    });
                }
                out.push(PortEvt::Frame {
                    port: port.into(),
                    frame,
                    ecc: true,
                })
            }
            Err(e) => tap.note(&format!("error-corrected frame did not parse: {e}")),
        }
    }
}

/// What a radio port's scheduler is doing (sent when it changes).
#[derive(Debug, Clone, PartialEq)]
pub struct SchedReport {
    /// `idle`, `sending`, `waiting` or `down`.
    pub state: &'static str,
    /// Why it waits (`voice`, `voice_gap`, `courtesy`, `paused`, `route`…).
    pub why: Option<&'static str>,
    /// Until when (unix ms), if known.
    pub until: Option<i64>,
    /// The channel is held by others or deliberately: transfer timers
    /// on this port should be paused.
    pub holds_timers: bool,
    pub queued: usize,
    /// Channel-sense sources in use (`data` is always there).
    pub sources: Vec<&'static str>,
    /// Voice is sensed directly (CI-V), not only inferred.
    pub senses_voice: bool,
    /// Voice inference switched off (radio streams its own GPS).
    pub inference_off: bool,
    pub air_used_ms: u64,
    pub air_budget_ms: u64,
    pub max_over_ms: u64,
}

/// Events from a port to the engine.
#[derive(Debug)]
pub enum PortEvt {
    State {
        port: String,
        state: &'static str,
        detail: Option<String>,
    },
    Frame {
        port: String,
        frame: Frame,
        /// It arrived error-corrected, so the sender runs Aether DV with
        /// error-corrected frames (ADR-0010).
        ecc: bool,
    },
    Outside {
        port: String,
        bytes: Vec<u8>,
    },
    /// Handed to the link (TCP accepted, or radio accepted and the estimated
    /// air time has passed). Not delivery.
    Transmitted {
        port: String,
        token: i64,
    },
    NotTransmitted {
        port: String,
        token: i64,
        reason: String,
    },
    /// Result of a CI-V Fast Data read or set (`action`: startup, read, set).
    RadioMode {
        port: String,
        action: &'static str,
        result: Result<bool, String>,
    },
    /// The scheduler's state changed.
    Sched {
        port: String,
        report: SchedReport,
    },
    /// The port held itself to have the radio's route re-read before
    /// transmitting ([`SerialParams::preflight`]); a `RouteHold(false)`
    /// lets it go.
    RouteCheck {
        port: String,
    },
    /// A text port finished transmitting (or gave up on) `PortCmd::Text`.
    TextSent {
        port: String,
        id: String,
        result: Result<(), String>,
    },
    /// A line of text a text port received, with its sender and addressee
    /// when it reads `TO DE FROM: text`.
    TextIn {
        port: String,
        from: Option<String>,
        to: Option<String>,
        body: String,
    },
    /// An flmsg envelope a text port received, checked or not.
    FlmsgIn {
        port: String,
        wrap: Result<crate::flmsg::Wrapped, String>,
    },
    /// A burst was handed to the radio (estimated air time follows).
    Burst {
        port: String,
        bytes: usize,
        air_ms: u64,
    },
    /// The OS finished writing a burst `blocked_ms` after it was handed
    /// over. The IC-9700 takes data only when it is ready to transmit
    /// (0-6.5 s on the bench), so transfer timers move by that much.
    /// `last_air_ms`: estimated air time of the last over written, which
    /// is still to go out.
    Written {
        port: String,
        blocked_ms: u64,
        last_air_ms: u64,
    },
}

fn deliver(port: &str, d: &mut Deframer, bytes: &[u8], out: &mut Vec<PortEvt>) {
    let mut ev = Vec::new();
    d.feed(bytes, &mut ev);
    for e in ev {
        match e {
            Event::Frame { frame, .. } => out.push(PortEvt::Frame {
                port: port.into(),
                frame,
                ecc: false,
            }),
            Event::Outside(b) => out.push(PortEvt::Outside {
                port: port.into(),
                bytes: b,
            }),
            Event::BadFrame { .. } | Event::Overflow { .. } => {}
        }
    }
}

async fn emit(tx: &mpsc::Sender<PortEvt>, evs: Vec<PortEvt>) -> bool {
    for e in evs {
        if tx.send(e).await.is_err() {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Ratflector

pub struct RflParams {
    pub tap: Tap,
    pub name: String,
    pub host: String,
    pub tcp_port: u16,
    pub password: Option<String>,
    pub callsign: String,
}

/// SM-6 / N6.1: detect a silently dead connection (NAT timeout, Wi-Fi roam)
/// within about two minutes: probe after 60 s idle, every 15 s, 4 probes.
pub fn enable_keepalive(s: &TcpStream) -> std::io::Result<()> {
    let ka = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(15));
    #[cfg(not(any(target_os = "windows", target_os = "openbsd", target_os = "haiku")))]
    let ka = ka.with_retries(4);
    socket2::SockRef::from(s).set_tcp_keepalive(&ka)
}

async fn read_opt(rd: &mut Option<OwnedReadHalf>, buf: &mut [u8]) -> std::io::Result<usize> {
    match rd {
        Some(r) => r.read(buf).await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d.into()).await,
        None => std::future::pending().await,
    }
}

pub async fn run_ratflector(
    p: RflParams,
    mut cmd: mpsc::Receiver<PortCmd>,
    evt: mpsc::Sender<PortEvt>,
) {
    use aether_rfl::{Action, Client, Config, State};
    let epoch = Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    let mut cfg = Config::new(&p.callsign);
    cfg.password = p.password.clone();
    let mut client = Client::new(cfg);
    let mut rd: Option<OwnedReadHalf> = None;
    let mut wr: Option<OwnedWriteHalf> = None;
    let mut deframer = Deframer::default();
    let mut waiting: VecDeque<(Vec<u8>, Option<i64>)> = VecDeque::new();
    let mut actions = client.start();
    let mut buf = vec![0u8; 8192];
    loop {
        // Perform actions until none are left.
        while !actions.is_empty() {
            let mut out = Vec::new();
            for a in std::mem::take(&mut actions) {
                match a {
                    Action::Connect => {
                        out.push(PortEvt::State {
                            port: p.name.clone(),
                            state: "connecting",
                            detail: None,
                        });
                        match tokio::time::timeout(
                            Duration::from_secs(10),
                            TcpStream::connect((p.host.as_str(), p.tcp_port)),
                        )
                        .await
                        {
                            Ok(Ok(s)) => {
                                let _ = s.set_nodelay(true);
                                if let Err(e) = enable_keepalive(&s) {
                                    tracing::warn!("{}: TCP keepalive not enabled: {e}", p.name);
                                }
                                let (r, w) = s.into_split();
                                rd = Some(r);
                                wr = Some(w);
                                actions.extend(client.on_connected(now()));
                            }
                            Ok(Err(e)) => {
                                out.push(PortEvt::State {
                                    port: p.name.clone(),
                                    state: "backoff",
                                    detail: Some(e.to_string()),
                                });
                                actions.extend(client.on_connect_failed(now()));
                            }
                            Err(_) => {
                                out.push(PortEvt::State {
                                    port: p.name.clone(),
                                    state: "backoff",
                                    detail: Some("connect timed out".into()),
                                });
                                actions.extend(client.on_connect_failed(now()));
                            }
                        }
                    }
                    Action::Send(b) => {
                        if let Some(w) = wr.as_mut() {
                            if w.write_all(&b).await.is_err() {
                                actions.extend(client.on_disconnected(now()));
                            }
                        }
                    }
                    Action::Deliver(b) => {
                        p.tap.rx(&b);
                        deliver(&p.name, &mut deframer, &b, &mut out)
                    }
                    Action::Close => {
                        rd = None;
                        wr = None;
                        deframer = Deframer::default();
                    }
                    Action::Up(reason) => {
                        out.push(PortEvt::State {
                            port: p.name.clone(),
                            state: "up",
                            detail: Some(
                                match reason {
                                    aether_rfl::UpReason::NoAuthRequired => "no login required",
                                    aether_rfl::UpReason::Authenticated => "logged in",
                                    aether_rfl::UpReason::OldSchoolNoBanner => {
                                        "older server (no greeting)"
                                    }
                                    aether_rfl::UpReason::OldSchoolUnrecognisedBanner => {
                                        "older server (unrecognised greeting)"
                                    }
                                }
                                .to_string(),
                            ),
                        });
                        p.tap.note(&format!("connected: {reason:?}"));
                        while let Some((b, tok)) = waiting.pop_front() {
                            p.tap.tx(&b);
                            let ok = match wr.as_mut() {
                                Some(w) => w.write_all(&b).await.is_ok(),
                                None => false,
                            };
                            if let Some(t) = tok {
                                out.push(if ok {
                                    PortEvt::Transmitted {
                                        port: p.name.clone(),
                                        token: t,
                                    }
                                } else {
                                    PortEvt::NotTransmitted {
                                        port: p.name.clone(),
                                        token: t,
                                        reason: "write failed".into(),
                                    }
                                });
                            }
                        }
                    }
                    Action::AuthFailed(m) => {
                        out.push(PortEvt::State {
                            port: p.name.clone(),
                            state: "auth_failed",
                            detail: Some(m),
                        });
                    }
                    Action::Retrying { delay, .. } => {
                        out.push(PortEvt::State {
                            port: p.name.clone(),
                            state: "backoff",
                            detail: Some(format!("retry in {} s", delay / 1000)),
                        });
                    }
                }
            }
            if !emit(&evt, out).await {
                return;
            }
        }
        let deadline = client
            .next_deadline()
            .map(|ms| epoch + Duration::from_millis(ms));
        tokio::select! {
            r = read_opt(&mut rd, &mut buf) => match r {
                Ok(0) | Err(_) => {
                    p.tap.note("disconnected");
                    actions.extend(client.on_disconnected(now()))
                }
                Ok(n) => actions.extend(client.on_bytes(now(), &buf[..n])),
            },
            c = cmd.recv() => match c {
                None => return,
                Some(PortCmd::Send { bytes, token, .. }) => {
                    if let (State::Up, Some(w)) = (client.state(), wr.as_mut()) {
                        p.tap.tx(&bytes);
                        let ok = w.write_all(&bytes).await.is_ok();
                        let ev = match (ok, token) {
                            (true, Some(t)) => vec![PortEvt::Transmitted { port: p.name.clone(), token: t }],
                            (false, Some(t)) => vec![PortEvt::NotTransmitted { port: p.name.clone(), token: t, reason: "write failed".into() }],
                            _ => vec![],
                        };
                        if !ok {
                            actions.extend(client.on_disconnected(now()));
                        }
                        if !emit(&evt, ev).await { return; }
                    } else if waiting.len() < 200 {
                        waiting.push_back((bytes, token));
                    } else if let Some(t) = token {
                        if !emit(&evt, vec![PortEvt::NotTransmitted { port: p.name.clone(), token: t, reason: "not connected; queue full".into() }]).await { return; }
                    }
                }
                // Channel sense and holds are for radio ports.
                Some(_) => {}
            },
            _ = sleep_until_opt(deadline) => actions.extend(client.on_timeout(now())),
        }
    }
}

// ---------------------------------------------------------------------------
// Serial radio

pub struct SerialParams {
    pub tap: Tap,
    pub name: String,
    pub path: String,
    pub baud: u32,
    pub mode: String,
    /// The OS driver's XON/XOFF (legacy `flow = "software"`).
    pub software_flow: bool,
    /// The engine honours the radio's XOFF/XON itself: no burst starts
    /// while the radio says XOFF; the two bytes are removed from received
    /// data (yEnc escapes them, so they are never payload).
    pub xonxoff: bool,
    /// Most bytes the radio takes for one over (`None`: no limit). The
    /// IC-9700 kept ~260 of a 1260-byte write and dropped the rest;
    /// 179-byte writes always went out whole.
    pub piece_cap: Option<usize>,
    /// Courtesy preset for the configured route.
    pub preset: PathPreset,
    /// Operator overrides of the preset (`[port.route]` advanced fields).
    pub tuning: Tuning,
    /// Infer voice from relayed D-PRS/NMEA slow data (docs/10 §4.11).
    pub infer_voice: bool,
    /// Start with the route guard holding the port (until the engine's
    /// first check releases it), so nothing slips out before it.
    pub start_held: bool,
    /// Have the radio's route re-read before the first transmission after
    /// [`PREFLIGHT_QUIET_MS`] of quiet (repeater ports with CI-V): with CI-V
    /// Transceive off the radio announces no change, and the regular
    /// re-read is a minute apart (bench Test 3).
    pub preflight: bool,
    /// How frames go on the air at start (`PortCmd::Link` changes it).
    pub link: LinkMode,
    /// Raise DTR when the port opens. Kenwood radios stay silent without
    /// it (TH-D75, macrats). Linux and macOS raise DTR on open anyway;
    /// Windows leaves it off unless asked. Not for Icom radios, whose USB
    /// SEND / keying settings can put PTT or CW on DTR. `dtr` in the
    /// port's configuration overrides this.
    pub dtr: bool,
    /// Raise RTS when the port opens (`rts` in the configuration). Windows
    /// leaves it off unless asked.
    pub rts: bool,
}

/// Whether a radio profile needs DTR raised on open ([`SerialParams::dtr`]).
pub fn wants_dtr(profile: &str) -> bool {
    profile.starts_with("kenwood-")
}

/// Quiet time after which a repeater port re-reads the route before sending.
/// Long enough that the overs of one transfer don't each wait for a read.
pub const PREFLIGHT_QUIET_MS: u64 = 20_000;

/// Optional overrides of a path preset.
#[derive(Debug, Clone, Default)]
pub struct Tuning {
    pub holdoff_ms: Option<u64>,
    pub jitter_ms: Option<u64>,
    pub voice_gap_ms: Option<u64>,
    pub min_gap_ms: Option<u64>,
    pub max_over_ms: Option<u64>,
    pub duty_percent: Option<u32>,
    pub duty_window_s: Option<u64>,
    pub piece_gap_ms: Option<u64>,
}

/// The scheduler profile for a mode, route preset and sensing.
pub fn profile_for(mode: &str, preset: PathPreset, senses_voice: bool, t: &Tuning) -> ModeProfile {
    let base = if mode == "fast" {
        ModeProfile::dv_fast_placeholder()
    } else {
        ModeProfile::dv_slow_placeholder()
    };
    let mut p = base.for_path(preset, senses_voice);
    if let Some(v) = t.holdoff_ms {
        p.holdoff_ms = v;
    }
    if let Some(v) = t.jitter_ms {
        p.jitter_ms = v;
    }
    if let Some(v) = t.voice_gap_ms {
        p.voice_gap_ms = v;
    }
    if let Some(v) = t.min_gap_ms {
        p.min_gap_ms = v;
    }
    if let Some(v) = t.max_over_ms {
        p.max_burst_ms = v;
    }
    if let Some(v) = t.duty_percent {
        p.duty_permille = v * 10;
    }
    if let Some(v) = t.duty_window_s {
        p.duty_window_ms = v * 1000;
    }
    if let Some(v) = t.piece_gap_ms {
        p.piece_gap_ms = v;
    }
    p
}

enum Io {
    Rx(Vec<u8>),
    Lost(String),
    Accepted(Vec<u64>, usize),
    /// XOFF held longer than [`XOFF_LIMIT`]; writing resumed anyway.
    XoffTimeout,
}

const XON: u8 = 0x11;
const XOFF: u8 = 0x13;
/// Most bytes written for one over on DV slow data: 179-byte writes always
/// went out whole on the IC-9700 and ID-52 PLUS; a 1260-byte one did not.
pub const SLOW_PIECE_BYTES: usize = 180;

/// Most bytes written for one over: on DV slow data `piece_bytes` or
/// [`SLOW_PIECE_BYTES`] (what the radios took for one over on the bench);
/// on Fast Data only if `piece_bytes` is set (no radio's limit is measured).
pub fn piece_cap(mode: &str, piece_bytes: Option<usize>) -> Option<usize> {
    if mode == "slow" {
        Some(piece_bytes.unwrap_or(SLOW_PIECE_BYTES))
    } else {
        piece_bytes
    }
}
/// Bytes per write for a frame bigger than the radio's piece size.
const FRAME_CHUNK: usize = 32;

/// Split a burst into contiguous pieces of whole items (`ends`: where
/// each item ends), at most `cap` bytes each where an item allows it.
fn radio_pieces<'a>(b: &'a [u8], ends: &[usize], cap: usize) -> Vec<&'a [u8]> {
    let (mut out, mut start, mut prev) = (Vec::new(), 0, 0);
    for &end in ends
        .iter()
        .chain((ends.last() != Some(&b.len())).then_some(&b.len()))
    {
        if end - start > cap && prev > start {
            out.push(&b[start..prev]);
            start = prev;
        }
        prev = end;
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}
/// Longest XOFF honoured before writing resumes (D-RATS waits 15 s).
const XOFF_LIMIT: Duration = Duration::from_secs(20);
/// Longest a read waits for a byte: also the longest a waiting write
/// waits for its turn on the port.
const READ_POLL: Duration = Duration::from_millis(10);
/// Timeout of each write call (a write normally takes milliseconds).
const WRITE_CALL: Duration = Duration::from_secs(2);
/// A write that makes no progress for this long means the port is lost.
const WRITE_STALL: Duration = Duration::from_secs(10);

/// One thread owns a serial port and takes turns reading and writing.
///
/// serialport opens a Windows COM port for synchronous I/O, and Windows
/// runs one call at a time on such a handle, even on a duplicated one.
/// Aether DV used to read on one thread and write on another: the writer
/// then waited behind the reader's back-to-back reads, 6 to 134 s on an
/// IC-9700 in the December 2026 tests, while text pasted into PuTTY keyed
/// the same radio at once. With one thread a write waits at most
/// [`READ_POLL`]. The CI-V port has always worked this way.
struct SerialIo {
    port: Box<dyn serialport::SerialPort>,
    io: mpsc::Sender<Io>,
    /// The engine honours the radio's XOFF/XON (`flow = "xonxoff"`).
    xonxoff: bool,
    /// The radio's last flow byte was XOFF.
    xoff: bool,
}

impl SerialIo {
    fn run(
        mut self,
        jobs: std::sync::mpsc::Receiver<(Vec<u64>, Vec<u8>, Vec<usize>)>,
        piece_bytes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        piece_gap_ms: std::sync::Arc<std::sync::atomic::AtomicU64>,
        on_air_ms: impl Fn(usize) -> u64,
    ) {
        use std::sync::mpsc::TryRecvError;
        loop {
            let (ids, bytes, ends) = match jobs.try_recv() {
                Ok(job) => job,
                Err(TryRecvError::Empty) => {
                    if self.read_once().is_err() {
                        return;
                    }
                    continue;
                }
                Err(TryRecvError::Disconnected) => return,
            };
            let piece_cap =
                Some(piece_bytes.load(std::sync::atomic::Ordering::SeqCst)).filter(|&n| n > 0);
            // The radio holds one over's worth: write the burst in
            // item-aligned pieces of at most `piece_cap` bytes, each in one
            // go, and let each go on the air before the next (bench
            // large-file test: a 1260-byte write lost all but ~260 bytes).
            // A single frame larger than the cap goes in small XOFF-checked
            // chunks: split overs, but nothing lost.
            let pieces = match piece_cap {
                Some(cap) if bytes.len() > cap => radio_pieces(&bytes, &ends, cap),
                _ => vec![&bytes[..]],
            };
            let mut last = 0;
            for (i, piece) in pieces.iter().enumerate() {
                if i > 0 {
                    let gap = piece_gap_ms.load(std::sync::atomic::Ordering::Relaxed);
                    let wait = Duration::from_millis(on_air_ms(last) + gap);
                    if self.read_for(wait).is_err() {
                        return;
                    }
                }
                let chunk = match piece_cap {
                    Some(cap) if piece.len() > cap => FRAME_CHUNK,
                    _ => piece.len().max(1),
                };
                for c in piece.chunks(chunk) {
                    if self.hold().is_err() {
                        return;
                    }
                    if let Err(e) = self.write(c) {
                        let _ = self
                            .io
                            .blocking_send(Io::Lost(format!("write failed: {e}")));
                        return;
                    }
                }
                last = piece.len();
            }
            if self.io.blocking_send(Io::Accepted(ids, last)).is_err() {
                return;
            }
        }
    }

    /// One read of at most [`READ_POLL`]. `Err` once the port or the
    /// engine is gone (the engine has been told).
    fn read_once(&mut self) -> Result<(), ()> {
        let mut b = [0u8; 1024];
        match self.port.read(&mut b) {
            Ok(0) => Ok(()),
            Ok(n) => {
                if self.xonxoff {
                    if let Some(&c) = b[..n].iter().rev().find(|&&c| c == XON || c == XOFF) {
                        self.xoff = c == XOFF;
                    }
                }
                self.io
                    .blocking_send(Io::Rx(b[..n].to_vec()))
                    .map_err(|_| ())
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Ok(()),
            Err(e) => {
                let _ = self.io.blocking_send(Io::Lost(e.to_string()));
                Err(())
            }
        }
    }

    /// Keep reading for `d`.
    fn read_for(&mut self, d: Duration) -> Result<(), ()> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.read_once()?;
        }
        Ok(())
    }

    /// Keep reading while the radio says XOFF, up to [`XOFF_LIMIT`].
    fn hold(&mut self) -> Result<(), ()> {
        let since = Instant::now();
        while self.xoff {
            if since.elapsed() > XOFF_LIMIT {
                self.xoff = false;
                let _ = self.io.blocking_send(Io::XoffTimeout);
                break;
            }
            self.read_once()?;
        }
        Ok(())
    }

    /// Write all of `b` and wait until the OS has sent it.
    fn write(&mut self, mut b: &[u8]) -> std::io::Result<()> {
        self.port.set_timeout(WRITE_CALL)?;
        let mut progress = Instant::now();
        let r = loop {
            if b.is_empty() {
                break self.port.flush();
            }
            match self.port.write(b) {
                Ok(n) if n > 0 => {
                    b = &b[n..];
                    progress = Instant::now();
                }
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => break Err(e),
            }
            if progress.elapsed() > WRITE_STALL {
                break Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "no byte written in 10 s",
                ));
            }
        };
        self.port.set_timeout(READ_POLL)?;
        r
    }
}

/// Holds and channel sense that outlive a reconnect.
struct Persist {
    route_hold: bool,
    /// No pre-transmission route read is needed before this time.
    fresh_until: u64,
    /// `Some(None)` = paused until resumed; `Some(Some(t))` = until t.
    pause: Option<Option<u64>>,
    sense: ChannelSense,
    infer: VoiceInference,
    preset: PathPreset,
}

impl Persist {
    /// Apply a non-send command. Returns true if the profile must change.
    fn apply(&mut self, c: &PortCmd, now: u64, sched: Option<&mut Scheduler>, tap: &Tap) -> bool {
        match c {
            PortCmd::Send { .. }
            | PortCmd::Withdraw { .. }
            | PortCmd::PieceBytes(_)
            | PortCmd::Text { .. }
            | PortCmd::Link(_) => {}
            PortCmd::Channel { source, busy } => tap.event(
                "channel",
                serde_json::json!({ "source": source.as_str(), "busy": busy.map(Busy::as_str) }),
            ),
            PortCmd::Sources(list) => tap.event(
                "sources",
                serde_json::json!(list.iter().map(|s| s.as_str()).collect::<Vec<_>>()),
            ),
            PortCmd::RouteHold(h) => tap.event("route_hold", serde_json::json!({ "held": h })),
            PortCmd::Pause(ms) => tap.event("pause", serde_json::json!({ "ms": ms })),
            PortCmd::Resume => tap.event("resume", serde_json::json!({})),
            PortCmd::Preset(pr) => {
                tap.event("preset", serde_json::json!({ "preset": format!("{pr:?}") }))
            }
        }
        match c {
            PortCmd::Send { .. }
            | PortCmd::Withdraw { .. }
            | PortCmd::PieceBytes(_)
            | PortCmd::Text { .. }
            | PortCmd::Link(_) => false,
            PortCmd::Channel { source, busy } => {
                if let Some(agg) = self.sense.report(*source, *busy) {
                    if let Some(s) = sched {
                        s.on_channel(now, agg);
                    }
                }
                false
            }
            PortCmd::Sources(list) => {
                let had = self.sense.senses_voice();
                for s in self.sense.sources() {
                    if !list.contains(&s) {
                        self.sense.remove(s);
                    }
                }
                for s in list {
                    if !self.sense.sources().contains(s) {
                        self.sense.report(*s, None);
                    }
                }
                if let Some(s) = sched {
                    s.on_channel(now, self.sense.current());
                    s.set_sensed(!self.sense.sources().is_empty());
                }
                had != self.sense.senses_voice()
            }
            PortCmd::RouteHold(h) => {
                self.route_hold = *h;
                if !*h {
                    self.fresh_until = now + PREFLIGHT_QUIET_MS;
                }
                if let Some(s) = sched {
                    s.set_route_held(*h, now);
                }
                false
            }
            PortCmd::Pause(ms) => {
                let until = ms.map(|m| now + m);
                self.pause = Some(until);
                if let Some(s) = sched {
                    s.pause(until, now);
                }
                false
            }
            PortCmd::Resume => {
                self.pause = None;
                if let Some(s) = sched {
                    s.resume(now);
                }
                false
            }
            PortCmd::Preset(pr) => {
                let changed = self.preset != *pr;
                self.preset = *pr;
                changed
            }
        }
    }

    fn restore(&self, s: &mut Scheduler, now: u64) {
        s.set_route_held(self.route_hold, now);
        if let Some(until) = self.pause {
            s.pause(until, now);
        }
        s.set_sensed(!self.sense.sources().is_empty());
        s.on_channel(now, self.sense.current());
    }
}

fn report(s: &mut Scheduler, now: u64, unix_now: i64, p: &Persist) -> SchedReport {
    let status = s.status(now);
    let (state, why, until, holds) = match status {
        Status::Idle => ("idle", None, None, false),
        Status::Sending => ("sending", None, None, false),
        Status::Down => ("down", None, None, false),
        Status::Waiting { why, until } => (
            "waiting",
            Some(why.as_str()),
            until.map(|u| unix_now + u.saturating_sub(now) as i64),
            why.holds_timers(),
        ),
    };
    let mut sources = vec!["data"];
    sources.extend(p.sense.sources().iter().map(|s| s.as_str()));
    if !p.infer.disabled() {
        sources.push("inferred_voice");
    }
    SchedReport {
        state,
        why,
        until,
        holds_timers: holds,
        queued: s.queued(),
        sources,
        senses_voice: p.sense.senses_voice(),
        inference_off: p.infer.disabled(),
        air_used_ms: s.air_used(now),
        air_budget_ms: s.air_budget(),
        max_over_ms: s.profile().max_burst_ms,
    }
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub async fn run_serial(
    p: SerialParams,
    mut cmd: mpsc::Receiver<PortCmd>,
    evt: mpsc::Sender<PortEvt>,
) {
    let epoch = Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    // Shared with the writer thread, kept across reconnects (0 = no limit).
    let piece_bytes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(
        p.piece_cap.unwrap_or(0),
    ));
    let cap_of = |a: &std::sync::atomic::AtomicUsize| {
        Some(a.load(std::sync::atomic::Ordering::Relaxed)).filter(|&n| n > 0)
    };
    let mut persist = Persist {
        route_hold: p.start_held,
        fresh_until: 0,
        pause: None,
        sense: ChannelSense::default(),
        infer: VoiceInference::default(),
        preset: p.preset,
    };
    let make_profile =
        |ps: &Persist| profile_for(&p.mode, ps.preset, ps.sense.senses_voice(), &p.tuning);
    let mut link = p.link;
    let mut next_item = 1u64;
    // Scheduler item -> engine token. An error-corrected frame is several
    // items with one token: it is transmitted when its last item is.
    let mut tokens: std::collections::HashMap<u64, i64> = std::collections::HashMap::new();
    let mut last_report: Option<SchedReport> = None;
    loop {
        // SM-1: Opening. Exclusive open; nothing is written on open.
        let path = p.path.clone();
        let (baud, soft, dtr, rts) = (p.baud, p.software_flow, p.dtr, p.rts);
        let opened = tokio::task::spawn_blocking(move || {
            let b = serialport::new(&path, baud)
                .timeout(READ_POLL)
                .flow_control(if soft {
                    serialport::FlowControl::Software
                } else {
                    serialport::FlowControl::None
                });
            let mut port = if dtr { b.dtr_on_open(true) } else { b }.open()?;
            if rts {
                port.write_request_to_send(true)?;
            }
            Ok::<_, serialport::Error>(port)
        })
        .await
        .expect("open task");
        let port = match opened {
            Ok(port) => port,
            Err(e) => {
                let _ = evt
                    .send(PortEvt::State {
                        port: p.name.clone(),
                        state: "absent",
                        detail: Some(e.to_string()),
                    })
                    .await;
                // Fail queued sends honestly while the radio is absent;
                // keep holds and channel reports for when it returns.
                while let Ok(c) = cmd.try_recv() {
                    match c {
                        PortCmd::Send { token: Some(t), .. } => {
                            let _ = evt
                                .send(PortEvt::NotTransmitted {
                                    port: p.name.clone(),
                                    token: t,
                                    reason: "radio not connected".into(),
                                })
                                .await;
                        }
                        PortCmd::PieceBytes(n) => {
                            piece_bytes.store(n, std::sync::atomic::Ordering::Relaxed);
                        }
                        PortCmd::Link(m) => link = m,
                        other => {
                            persist.apply(&other, now(), None, &p.tap);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let _ = evt
            .send(PortEvt::State {
                port: p.name.clone(),
                state: "ready",
                detail: Some(format!("{} @ {}", p.path, p.baud)),
            })
            .await;
        let (io_tx, mut io_rx) = mpsc::channel::<Io>(256);
        let (wr_tx, wr_rx) = std::sync::mpsc::channel::<(Vec<u64>, Vec<u8>, Vec<usize>)>();
        let piece_shared = piece_bytes.clone();
        let prof = make_profile(&persist);
        // Follows the profile when the route preset changes.
        let piece_gap = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(prof.piece_gap_ms));
        let gap_shared = piece_gap.clone();
        let on_air_ms = move |len: usize| {
            prof.tail_ms + (len as u64 * 1000) / prof.payload_rate_bps.max(1) as u64
        };
        let io = SerialIo {
            port,
            io: io_tx.clone(),
            xonxoff: p.xonxoff,
            xoff: false,
        };
        std::thread::spawn(move || io.run(wr_rx, piece_shared, gap_shared, on_air_ms));
        drop(io_tx);
        let mut sched = Scheduler::new(make_profile(&persist), epoch.elapsed().as_nanos() as u64);
        persist.restore(&mut sched, now());
        let mut deframer = Deframer::default();
        let mut ecc = aether_fec::Decoder::new(&aether_fec::Params::DEFAULT);
        // When each burst still being written was handed to the writer.
        let mut handed_at: std::collections::VecDeque<u64> = Default::default();
        let mut incoming: Option<u64> = None;
        let lost_reason = loop {
            // The last packet of a transmission is restored after a pause.
            let late = ecc.tick(now() as i64);
            if !late.is_empty() {
                let mut out = Vec::new();
                deliver_ecc(&p.name, &ecc, late, &p.tap, &mut out);
                sched.on_frame(now());
                if !emit(&evt, out).await {
                    return;
                }
            }
            // Don't transmit over the rest of another station's frame.
            let wait = incoming_wait_ms(piece_gap.load(std::sync::atomic::Ordering::Relaxed));
            let until = ecc
                .incoming_until(now() as i64, wait as i64)
                .map(|t| t as u64);
            if until.is_some() != incoming.is_some() {
                p.tap.event(
                    "incoming",
                    serde_json::json!({ "waiting": until.is_some() }),
                );
            }
            if until != incoming {
                incoming = until;
                sched.set_incoming(until, now());
            }
            if p.preflight
                && !persist.route_hold
                && handed_at.is_empty()
                && sched.queued() > 0
                && now() >= persist.fresh_until
            {
                persist.route_hold = true;
                sched.set_route_held(true, now());
                p.tap.event("route_check", serde_json::json!({}));
                let _ = evt
                    .send(PortEvt::RouteCheck {
                        port: p.name.clone(),
                    })
                    .await;
            }
            if let Some(burst) = sched.poll(now()) {
                let ids = burst.items.iter().map(|i| i.id).collect();
                let ends: Vec<usize> = burst
                    .items
                    .iter()
                    .scan(0, |end, i| {
                        *end += i.bytes.len();
                        Some(*end)
                    })
                    .collect();
                let (bytes, air_ms) =
                    (burst.bytes.len(), sched.profile().air_ms(burst.bytes.len()));
                p.tap.event(
                    "burst",
                    serde_json::json!({
                        "bytes": bytes, "frames": burst.items.len(), "airEstMs": air_ms,
                        "keyupEstMs": sched.profile().keyup_ms,
                        "pieces": cap_of(&piece_bytes).map_or(1, |c| if bytes > c { radio_pieces(&burst.bytes, &ends, c).len() } else { 1 }),
                    }),
                );
                p.tap.tx(&burst.bytes);
                handed_at.push_back(now());
                persist.fresh_until = persist.fresh_until.max(now() + PREFLIGHT_QUIET_MS);
                if wr_tx.send((ids, burst.bytes, ends)).is_err() {
                    break "writer stopped".to_string();
                }
                let _ = evt
                    .send(PortEvt::Burst {
                        port: p.name.clone(),
                        bytes,
                        air_ms,
                    })
                    .await;
            }
            let r = report(&mut sched, now(), unix_ms(), &persist);
            if last_report.as_ref() != Some(&r) {
                let changed = last_report.as_ref().is_none_or(|l| {
                    (l.state, l.why, l.queued == 0) != (r.state, r.why, r.queued == 0)
                });
                if changed {
                    p.tap.event(
                        "sched",
                        serde_json::json!({ "state": r.state, "why": r.why, "until": r.until, "queued": r.queued, "airUsedMs": r.air_used_ms }),
                    );
                }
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
                io = io_rx.recv() => match io {
                    None => break "port threads stopped".to_string(),
                    Some(Io::Lost(e)) => break e,
                    Some(Io::XoffTimeout) => {
                        p.tap.note(&format!("XOFF held over {} s; writing resumed", XOFF_LIMIT.as_secs()));
                    }
                    Some(Io::Rx(mut b)) => {
                        p.tap.rx(&b);
                        if p.xonxoff {
                            for &c in b.iter().filter(|&&c| c == XON || c == XOFF) {
                                p.tap.event("flow", serde_json::json!({ "xoff": c == XOFF }));
                            }
                            b.retain(|&c| c != XON && c != XOFF);
                            if b.is_empty() {
                                continue;
                            }
                        }
                        let t = now();
                        sched.on_rx(t);
                        let mut out = Vec::new();
                        deliver(&p.name, &mut deframer, &b, &mut out);
                        let packets = ecc.stats.packets;
                        let fixed = ecc.feed(&b, t as i64);
                        deliver_ecc(&p.name, &ecc, fixed, &p.tap, &mut out);
                        // Packets count as data even when they complete no
                        // new frame (a resent copy, or the parity overs).
                        if ecc.stats.packets > packets
                            || out.iter().any(|e| matches!(e, PortEvt::Frame { .. }))
                        {
                            sched.on_frame(t);
                        }
                        if p.infer_voice {
                            let was_off = persist.infer.disabled();
                            let voice = out.iter().any(|e| matches!(e, PortEvt::Outside { bytes, .. } if persist.infer.feed(t, bytes)));
                            if voice {
                                p.tap.event("voice_inferred", serde_json::json!({}));
                                sched.on_voice_inferred(t);
                            }
                            if !was_off && persist.infer.disabled() {
                                p.tap.event(
                                    "voice_inference_off",
                                    serde_json::json!({ "reason": "steady GPS output: the radio streams its own position" }),
                                );
                            }
                        }
                        if !emit(&evt, out).await { return; }
                    }
                    Some(Io::Accepted(ids, len)) => {
                        // When the OS finished the write: separates PC/USB
                        // delay from the radio's own key-up in the summary.
                        p.tap.event("written", serde_json::json!({ "bytes": len }));
                        let blocked_ms = handed_at.pop_front().map_or(0, |t| now().saturating_sub(t));
                        persist.fresh_until = persist.fresh_until.max(now() + PREFLIGHT_QUIET_MS);
                        let last_air_ms = sched.profile().air_ms(len);
                        if !emit(&evt, vec![PortEvt::Written { port: p.name.clone(), blocked_ms, last_air_ms }]).await {
                            return;
                        }
                        sched.on_port_accepted_tail(now(), len);
                        let air = Duration::from_millis(sched.profile().air_ms(len));
                        for id in ids {
                            let Some(t) = tokens.remove(&id) else { continue };
                            if !tokens.values().any(|&v| v == t) {
                                let (evt, name) = (evt.clone(), p.name.clone());
                                tokio::spawn(async move {
                                    tokio::time::sleep(air).await;
                                    let _ = evt.send(PortEvt::Transmitted { port: name, token: t }).await;
                                });
                            }
                        }
                    }
                },
                c = cmd.recv() => match c {
                    None => return,
                    Some(PortCmd::Send { bytes, priority, token, link: force, receipts }) => {
                        let items = match force.unwrap_or(link) {
                            LinkMode::Ecc => match ecc_items(&bytes, cap_of(&piece_bytes), &receipts) {
                                Some((items, (tag, k))) => {
                                    // A repeater can send our own over back to us.
                                    ecc.mark_own(tag, k, now() as i64);
                                    items
                                }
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
                    Some(PortCmd::PieceBytes(n)) => {
                        piece_bytes.store(n, std::sync::atomic::Ordering::Relaxed);
                        p.tap.event("piece_bytes", serde_json::json!({ "bytes": n }));
                    }
                    Some(PortCmd::Withdraw { token }) => {
                        let ids: Vec<u64> = tokens.iter().filter(|(_, &t)| t == token).map(|(&id, _)| id).collect();
                        // `withdraw` on every item: none of the frame may go.
                        let taken = ids.iter().filter(|&&id| sched.withdraw(id)).count();
                        if taken > 0 {
                            tokens.retain(|_, t| *t != token);
                            p.tap.event("withdrawn", serde_json::json!({ "token": token }));
                            let ev = PortEvt::NotTransmitted { port: p.name.clone(), token, reason: "cancelled".into() };
                            if !emit(&evt, vec![ev]).await { return; }
                        }
                    }
                    Some(other) => {
                        if persist.apply(&other, now(), Some(&mut sched), &p.tap) {
                            let prof = make_profile(&persist);
                            piece_gap.store(prof.piece_gap_ms, std::sync::atomic::Ordering::Relaxed);
                            sched.set_profile(prof);
                        }
                    }
                },
                _ = tokio::time::sleep_until(wake.into()) => {}
            }
        };
        // SM-1 Lost: report everything not yet transmitted, then reopen.
        p.tap.note(&format!("lost: {lost_reason}"));
        let failed = sched.on_link_down();
        let mut out = vec![PortEvt::State {
            port: p.name.clone(),
            state: "lost",
            detail: Some(lost_reason),
        }];
        for item in failed {
            let Some(t) = tokens.remove(&item.id) else {
                continue;
            };
            tokens.retain(|_, v| *v != t);
            out.push(PortEvt::NotTransmitted {
                port: p.name.clone(),
                token: t,
                reason: "radio disconnected".into(),
            });
        }
        if !emit(&evt, out).await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_ddt2::{wrap, EscapeSet, PayloadEncoding};

    #[test]
    fn overs_through_a_repeater_wait_for_its_reply() {
        let none = Tuning::default();
        let gap = |preset| profile_for("fast", preset, false, &none).piece_gap_ms;
        assert_eq!(gap(PathPreset::Direct), 400);
        assert_eq!(gap(PathPreset::Repeater), 3_500);
        assert_eq!(gap(PathPreset::Reflector), 3_500);
        let set = Tuning {
            piece_gap_ms: Some(6_000),
            ..Tuning::default()
        };
        assert_eq!(
            profile_for("fast", PathPreset::Repeater, true, &set).piece_gap_ms,
            6_000
        );
    }

    #[test]
    fn the_wait_for_another_stations_overs_covers_the_gap() {
        // Direct and repeater defaults keep the 6 s wait.
        assert_eq!(incoming_wait_ms(400), 6_000);
        assert_eq!(incoming_wait_ms(3_500), 6_000);
        // 2026-12-10: a 6 s gap put the next over 6.45 s after the last.
        assert_eq!(incoming_wait_ms(6_000), 8_500);
        assert_eq!(incoming_wait_ms(u64::MAX), u64::MAX);
    }

    #[test]
    fn dtr_only_for_kenwood_radios() {
        assert!(wants_dtr("kenwood-tmd750"));
        assert!(wants_dtr("kenwood-thd75"));
        assert!(!wants_dtr("icom-ic9700"));
        assert!(!wants_dtr("icom-id52plus"));
    }

    fn wire(seq: u16, payload: Vec<u8>) -> Vec<u8> {
        let f = Frame::new(seq, 6, 4, "KK4ODA", "KK4ODA-1", payload);
        wrap(
            &f.encode(PayloadEncoding::Never).unwrap(),
            &EscapeSet::legacy(),
        )
        .unwrap()
    }

    fn noise(n: usize, seed: u32) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (x >> 16) as u8
            })
            .collect()
    }

    /// Where each enveloped frame in `b` ends.
    fn eob_ends(b: &[u8]) -> Vec<usize> {
        let mut ends = Vec::new();
        let mut i = 0;
        while let Some(p) = b[i..].windows(5).position(|w| w == b"[EOB]") {
            i += p + 5;
            ends.push(i);
        }
        ends
    }

    #[test]
    fn error_corrected_frames_split_between_packets_and_decode() {
        let w = wire(7, noise(120, 11));
        let (items, _) = ecc_items(&w, Some(SLOW_PIECE_BYTES), &[]).expect("one envelope");
        assert!(items.len() >= 4, "{} items", items.len());
        assert!(items.iter().all(|i| i.len() <= SLOW_PIECE_BYTES));
        // Each item is a whole transmission: the decoder resets between them.
        let mut d = aether_fec::Decoder::new(&aether_fec::Params::DEFAULT);
        let mut got = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let t = i as i64 * 5_000;
            got.extend(d.tick(t));
            got.extend(d.feed(item, t));
        }
        assert_eq!(got.len(), 1);
        let f = Frame::decode(&got[0]).expect("a DDT2 frame");
        assert_eq!((f.seq, f.payload.len()), (7, 120));
        assert_eq!(d.stats.rebuilt_with_parity, 0);
        // Not an envelope: left alone.
        assert!(ecc_items(b"hello", Some(180), &[]).is_none());
    }

    #[test]
    fn receipts_go_in_front_of_a_frame_and_come_back_out() {
        let raw = Frame::new(5, 1, 0, "W4AET", "KK4ODA", b"73".to_vec())
            .encode(aether_ddt2::PayloadEncoding::Never)
            .unwrap();
        let both = with_receipts(&[7, 0x1234], &raw);
        assert_eq!(&both[..7], &[RECEIPTS_MAGIC, 1, 2, 0, 7, 0x12, 0x34]);
        assert_eq!(split_receipts(&both), Some((vec![7, 0x1234], &raw[..])));
        // A plain DDT2 frame has none.
        assert_eq!(split_receipts(&raw), Some((Vec::new(), &raw[..])));
        // Short, or a later version: not read.
        assert_eq!(split_receipts(&[RECEIPTS_MAGIC, 1, 2, 0, 7]), None);
        assert_eq!(split_receipts(&[RECEIPTS_MAGIC, 2, 0]), None);
        // Through the error-correcting packets as one group.
        let w = wire(5, b"73".to_vec());
        let (items, _) = ecc_items(&w, Some(SLOW_PIECE_BYTES), &[7]).unwrap();
        let mut d = aether_fec::Decoder::new(&aether_fec::Params::DEFAULT);
        let got: Vec<Vec<u8>> = items.iter().flat_map(|i| d.feed(i, 0)).collect();
        let (seqs, f) = split_receipts(&got[0]).unwrap();
        assert_eq!((seqs, Frame::decode(f).unwrap().seq), (vec![7], 5));
        // Received: a receipt frame from the sender, then the frame.
        let mut out = Vec::new();
        deliver_ecc("rf", &d, got, &Tap::default(), &mut out);
        let kinds: Vec<(u8, u16)> = out
            .iter()
            .map(|e| match e {
                PortEvt::Frame { frame, .. } => (frame.kind, frame.seq),
                _ => panic!("a frame"),
            })
            .collect();
        assert_eq!(kinds, vec![(0x41, 7), (4, 5)]);
    }

    #[test]
    fn fast_data_is_cut_in_pieces_only_when_asked() {
        assert_eq!(piece_cap("slow", None), Some(SLOW_PIECE_BYTES));
        assert_eq!(piece_cap("slow", Some(220)), Some(220));
        assert_eq!(piece_cap("fast", None), None);
        assert_eq!(piece_cap("fast", Some(180)), Some(180));
    }

    #[test]
    fn a_slow_data_block_fits_one_radio_piece() {
        // Compressed file data looks random; check several samples.
        for seed in 1..20 {
            let w = wire(1, noise(120, seed));
            assert!(w.len() <= SLOW_PIECE_BYTES, "{} bytes on the wire", w.len());
        }
    }

    #[test]
    fn bursts_split_into_whole_frames_within_the_cap() {
        let frames: Vec<Vec<u8>> = (0..4).map(|i| wire(i, noise(120, i as u32 + 7))).collect();
        let reqack = wire(0, vec![1, 2, 3, 4]);
        let burst: Vec<u8> = frames.iter().chain([&reqack]).flatten().copied().collect();
        let pieces = radio_pieces(&burst, &eob_ends(&burst), SLOW_PIECE_BYTES);
        assert_eq!(pieces.concat(), burst, "nothing lost or reordered");
        for p in &pieces {
            assert!(p.len() <= SLOW_PIECE_BYTES, "{}", p.len());
            assert!(p.ends_with(b"[EOB]"), "whole frames only");
        }
        assert!(pieces.len() >= 4, "{} pieces", pieces.len());
        // Small bursts stay in one piece.
        let small = wire(1, b"hello".to_vec());
        assert_eq!(
            radio_pieces(&small, &eob_ends(&small), SLOW_PIECE_BYTES),
            vec![&small[..]]
        );
        // A frame bigger than the cap is kept whole (written in chunks).
        let big = wire(1, noise(400, 3));
        assert_eq!(
            radio_pieces(&big, &eob_ends(&big), SLOW_PIECE_BYTES),
            vec![&big[..]]
        );
    }
}
