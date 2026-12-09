//! Engine runtime: one task owns the store and protocol state; port drivers
//! and API sessions talk to it through channels.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aether_ddt2::{wrap, EnvelopeError, EscapeSet, Frame, PayloadEncoding};
use aether_link::legacy_arq::SenderConfig;
use aether_link::scheduler::Priority;
use aether_store::{ChatLine, Direction, PortRow, Store, TransferRow};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::config::{Config, PortConfig};
use crate::ports::{
    run_ratflector, run_serial, LinkMode, PortCmd, PortEvt, RflParams, SerialParams, Tuning,
};
use crate::station::{Effect, Station};
use crate::xfer::{self, Class, Dir, Snapshot, Transfers, XEffect};
use aether_link::scheduler::PathPreset;

mod delivery;
mod diag;
mod log;
mod messages;
mod positions;
mod radio;
mod ratflectors;
mod receipts;
mod recovery;
mod relay;
mod repeater;
mod text;
use crate::capture::Tap;
pub use diag::DiagCmd;
pub use log::{Ics309, LogCmd, LogQuery, LOG_ROW_LIMIT};
pub use messages::MsgCmd;
pub use positions::PosCmd;
pub use receipts::MAX_CHAT_SENDS;
pub use repeater::{RouteCmd, REFLECTOR_FILE_LIMIT};

pub type Reply<T> = oneshot::Sender<Result<T, ApiError>>;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ApiError {
    pub code: i64,
    pub message: String,
}

impl ApiError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        ApiError {
            code,
            message: message.into(),
        }
    }
}

pub const E_NOT_FOUND: i64 = 1404;
pub const E_SELF: i64 = 1422;
pub const E_INVALID: i64 = -32602;
pub const E_INTERNAL: i64 = -32603;

#[derive(Debug)]
pub enum Cmd {
    Hello(Reply<Value>),
    Ports(Reply<Value>),
    ChatSend {
        port: String,
        dst: String,
        body: String,
        reply: Reply<Value>,
    },
    ChatHistory {
        port: Option<String>,
        limit: u32,
        reply: Reply<Value>,
    },
    Stations(Reply<Value>),
    Ping {
        port: String,
        callsign: String,
        reply: Reply<Value>,
    },
    QueryCapabilities {
        port: String,
        callsign: String,
        reply: Reply<Value>,
    },
    /// `transfers.sendData`: a file the app read itself (file picker or
    /// drag and drop), so no path on the engine side is needed.
    SendData {
        port: String,
        peer: String,
        name: String,
        data: Vec<u8>,
        confirm_reflector: bool,
        reply: Reply<Value>,
    },
    /// `ports.setPieceBytes`: most bytes per over on a DV slow data port.
    SetPieceBytes {
        port: String,
        bytes: usize,
        reply: Reply<Value>,
    },
    /// `ports.setLink`: error-correcting (`ecc`) or D-RATS (`drats`)
    /// frames on a radio port.
    SetLink {
        port: String,
        mode: String,
        reply: Reply<Value>,
    },
    /// `ports.setChatSends`: receipts and resends for chat on a radio port.
    SetChatSends {
        port: String,
        sends: u32,
        reply: Reply<Value>,
    },
    /// `chat.resend`: send a line without a receipt once more.
    ChatResend {
        id: i64,
        reply: Reply<Value>,
    },
    /// `chat.cancel`: take back a queued chat line before it's sent.
    ChatCancel {
        port: String,
        id: i64,
        reply: Reply<Value>,
    },
    SendFile {
        port: String,
        peer: String,
        path: PathBuf,
        /// Confirmation for a reflector-scope port (docs/10 §4.6).
        confirm_reflector: bool,
        reply: Reply<Value>,
    },
    /// `ports.confirmRoute`, `ports.verifyRoute`, `ports.applyRoute`,
    /// `ports.pause`, `ports.resume`, `diag.repeaterCheck`.
    Route(RouteCmd, Reply<Value>),
    /// `messages.*` and `forms.*`.
    Message(MsgCmd, Reply<Value>),
    /// `diag.*`.
    Diag(DiagCmd, Reply<Value>),
    /// `log.entries` and `log.export` (ICS-309).
    Log(LogCmd, Reply<Value>),
    /// Positions (`stations.positions`, `stations.sendPosition`,
    /// `position.settings`, `position.configure`, `position.reset`).
    Position(PosCmd, Reply<Value>),
    /// `ports.readRadioMode` (`set: None`) / `ports.setRadioMode`.
    RadioMode {
        port: String,
        set: Option<bool>,
        confirm: bool,
        reply: Reply<Value>,
    },
    Transfers {
        include_finished: bool,
        /// Newest first, at most this many.
        limit: u32,
        reply: Reply<Value>,
    },
    CancelTransfer {
        id: String,
        reply: Reply<Value>,
    },
    /// Add a ratflector port, stored in the database (docs/ratflectors.md).
    RatflectorAdd {
        rfl: RatflectorSpec,
        reply: Reply<Value>,
    },
    /// Change a ratflector added in the app. `password`: `None` keeps it,
    /// `Some(None)` removes it.
    RatflectorEdit {
        id: String,
        host: String,
        tcp_port: u16,
        password: Option<Option<String>>,
        reply: Reply<Value>,
    },
    RatflectorRemove {
        id: String,
        reply: Reply<Value>,
    },
    /// Connect or disconnect a ratflector added in the app, keeping it.
    RatflectorSetEnabled {
        id: String,
        enabled: bool,
        reply: Reply<Value>,
    },
    /// The ratflectors added in the app, including disabled ones.
    Ratflectors(Reply<Value>),
}

/// A ratflector to add in the app.
#[derive(Debug, Clone)]
pub struct RatflectorSpec {
    pub name: String,
    pub host: String,
    pub tcp_port: u16,
    pub password: Option<String>,
}

/// Largest file accepted by `transfers.sendFile` (legacy transfers of this
/// size already take hours on DV slow data).
pub const MAX_SEND_BYTES: u64 = 16 << 20;

/// Event pushed to API subscribers.
#[derive(Debug, Clone, Serialize)]
pub struct ApiEvent {
    pub cursor: u64,
    pub topic: &'static str,
    pub data: Value,
}

#[derive(Clone)]
pub struct EngineHandle {
    pub cmd: mpsc::Sender<Cmd>,
    pub events: broadcast::Sender<ApiEvent>,
}

struct PortState {
    kind: &'static str,
    path_kind: &'static str,
    state: &'static str,
    detail: Option<String>,
    tx: mpsc::Sender<PortCmd>,
    tap: Tap,
    /// CI-V control channel and radio profile, for serial ports that have one.
    civ: Option<(crate::config::CivConfig, &'static aether_civ::Model)>,
    /// Last Fast Data setting the radio reported over CI-V.
    radio_fast: Option<bool>,
    /// Repeater operation state (radio ports only).
    link: Option<repeater::RadioLink>,
    /// Most bytes per over on DV slow data (`None`: no limit or not slow).
    piece_bytes: Option<usize>,
    /// The same from the configuration file, before any change in the app.
    piece_bytes_config: Option<usize>,
    /// How frames go on the air (radio ports only).
    link_mode: Option<LinkMode>,
    /// Most transmissions of a chat line that asks for a receipt; 0 asks
    /// for none (`chat_sends`, ADR-0011).
    chat_sends: u32,
    /// `host:port` of a ratflector port.
    address: Option<String>,
    /// A ratflector port with a password set.
    login: bool,
    /// Added in the app (stored in the database), not in the configuration file.
    from_app: bool,
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn transfer_json(t: &TransferRow, saved: Option<&PathBuf>) -> Value {
    json!({
        "id": t.id, "direction": t.direction, "protocol": t.protocol, "peer": t.peer,
        "portId": t.port_id, "filename": t.filename, "totalBytes": t.total_bytes,
        "doneBytes": t.done_bytes, "blockSize": t.block_size, "state": t.state,
        "stateReason": t.state_reason, "priority": 50, "retries": t.retries,
        "rateBps": null, "wrapWarning": t.wrap_warning, "savedPath": saved,
        "receiptAt": t.receipt_at, "receiptBy": t.receipt_by,
    })
}

/// Largest file the app can hand over in one API message (`transfers.sendData`);
/// at DV slow data rates even this takes many hours.
pub const MAX_SEND_DATA_BYTES: usize = 4 << 20;

/// Where received files go without `files_dir`: Documents/Aether DV/Received/CALL
/// (one folder per station, so two engines on one PC don't mix), else next to
/// the database, else the temp directory.
fn default_files_dir(callsign: &str, db: Option<&std::path::Path>) -> PathBuf {
    if let Some(docs) = dirs::document_dir() {
        return docs.join("Aether DV").join("Received").join(callsign);
    }
    match db {
        Some(db) => db.with_file_name("received"),
        None => std::env::temp_dir().join("aether-received"),
    }
}

/// ARQ-1 sender parameters per path. Blocks start at 256 B on DV slow data
/// and 512 B on Fast Data (SM-4); every choice stays within the legacy
/// 4 KiB in-flight cap. The RTO starts near the legacy 12 s floor on RF so a
/// lost offer is re-polled before a D-RATS receiver's ~20 s start wait ends.
///
/// Through a repeater (`repeater`), answers take far longer: on 2026-12-06
/// through WX4GPB C the IC-9700 answered a file offer about a minute
/// later (voice holds, waits for the rest of incoming frames, and its radio
/// holding writes for 38 s). A 12 s RTO sent the offer 4 times and the
/// acknowledgement request 3 times, each drawing another answer. There the
/// RTO starts at 60 s, which also sets the session request waits
/// (`xfer::ctl_wait`).
pub fn arq_config(path_kind: &str, repeater: bool) -> SenderConfig {
    let mut c = SenderConfig::legacy_defaults();
    match path_kind {
        "internet" => {
            // No air time: writes reach the socket at once, so an ACK can
            // legitimately arrive within milliseconds. A non-zero estimate
            // here would make the stale-ACK guard (P20) treat every fresh
            // ACK as stale and stall each window until the RTO.
            c.block_size = 1024;
            c.path_rate_bps = u32::MAX;
            c.per_over_ms = 0;
            c.rto_initial = 5_000;
            c.rto_min = 1_000;
        }
        "rf_link" => {
            // The modem corrects errors and retries; an over on HF can
            // take most of a minute, so the first wait is long.
            c.block_size = 1024;
            c.path_rate_bps = u32::MAX;
            c.per_over_ms = 0;
            c.rto_initial = 60_000;
            c.rto_min = 5_000;
        }
        "rf_packet" => {
            // About 100 B/s at 1200 baud; a 200-byte block is one UI
            // frame with its D-RATS envelope.
            c.block_size = 200;
            c.window = 8;
            c.path_rate_bps = 100;
            c.rto_initial = 15_000;
        }
        "rf_fast" => {
            c.block_size = 512;
            c.path_rate_bps = 350;
            c.rto_initial = 12_000;
        }
        _ => {
            // One block per over: a 120-byte block is ~170 bytes on the
            // wire, inside the radio's piece size (ports::SLOW_PIECE_BYTES).
            c.block_size = 120;
            // 8 blocks per REQACK (960 bytes in flight): half the round
            // trips of 4, which cost 3-5 s each with the IC-9700. D-RATS
            // receivers accept any count.
            c.window = 8;
            c.rto_initial = 12_000;
            // Measured on the bench (Test 5): see ModeProfile::dv_slow.
            c.path_rate_bps = 122;
            c.per_over_ms = 1_300;
        }
    }
    if repeater && path_kind != "internet" {
        c.rto_initial = REPEATER_RTO_MS;
        c.rto_max = c.rto_max.max(2 * REPEATER_RTO_MS);
    }
    c
}

/// First wait for an answer through a repeater (see [`arq_config`]).
pub const REPEATER_RTO_MS: u64 = 60_000;

/// Per-transfer bookkeeping the pure state machine doesn't need.
struct XferMeta {
    id: String,
    created_at: i64,
    sha256: Option<String>,
    /// The message this form transfer carries.
    message_id: Option<String>,
    /// Whether the message has been moved to `sending` for this transfer.
    message_sending: bool,
}

impl XferMeta {
    fn new(message_id: Option<String>) -> Self {
        XferMeta {
            id: uuid::Uuid::now_v7().to_string(),
            created_at: unix_ms(),
            sha256: None,
            message_id,
            message_sending: false,
        }
    }
}

fn chat_json(c: &ChatLine) -> Value {
    let mut v = json!({
        "id": c.id, "portId": c.port_id, "direction": if c.direction == Direction::In { "in" } else { "out" },
        "src": c.src, "dst": c.dst, "kind": c.kind, "body": c.body, "at": c.at, "txState": c.tx_state,
        "receiptAt": c.receipt_at,
    });
    // A raw line that is a valid position report carries it decoded, so a
    // client can show a position instead of the sentence.
    if c.kind == "raw" {
        if let Some(Ok(p)) = aether_geo::parse(&c.body) {
            v["position"] = json!({
                "callsign": p.station.to_ascii_uppercase(), "lat": p.lat, "lon": p.lon,
                "comment": p.comment, "sourceFmt": p.format.as_str(),
            });
        }
    }
    v
}

/// Encode a frame for the wire; if the escaped bytes would contain an
/// envelope marker (legacy defect P2), retry compressed (legacy receivers
/// accept compressed frames on every session).
fn to_wire(f: &Frame, enc: PayloadEncoding) -> Result<Vec<u8>, ApiError> {
    let try_enc = |e| {
        let raw = f
            .encode(e)
            .map_err(|err| ApiError::new(E_INVALID, format!("cannot encode: {err}")))?;
        Ok::<_, ApiError>(wrap(&raw, &EscapeSet::legacy()))
    };
    match try_enc(enc)? {
        Ok(w) => Ok(w),
        Err(EnvelopeError::PoisonMarker) => try_enc(PayloadEncoding::Always)?.map_err(|_| {
            ApiError::new(
                E_INVALID,
                "text contains a D-RATS frame marker ([SOB]/[EOB]); please rephrase",
            )
        }),
    }
}

struct Engine {
    /// For results of blocking work (CI-V) to come back as port events.
    evt_tx: mpsc::Sender<PortEvt>,
    station: Station,
    store: Store,
    ports: HashMap<String, PortState>,
    events: broadcast::Sender<ApiEvent>,
    cursor: u64,
    started: Instant,
    rpc_job: u16,
    xfers: Transfers,
    xfer_meta: HashMap<u64, XferMeta>,
    files_dir: PathBuf,
    /// Where each received file was saved, by transfer id (this run only).
    saved_files: HashMap<String, PathBuf>,
    capture_dir: PathBuf,
    /// Configuration without secrets, for support bundles.
    config_summary: Value,
    /// Radio GPS-TX output extraction, per serial port.
    scanners: HashMap<String, aether_geo::Scanner>,
    /// Live position from `[gps]`, if configured.
    gps: Option<positions::GpsState>,
    own_position: Option<crate::config::PositionConfig>,
    /// The running GPS reader; dropping it stops the reader.
    gps_task: Option<crate::gps::GpsTask>,
    /// Generation of the running reader; events of others are dropped.
    gps_gen: u64,
    gps_tx: crate::gps::GpsTx,
    /// `[gps]` and `[position]` as the configuration file has them.
    position_file: (
        Option<crate::config::GpsConfig>,
        Option<crate::config::PositionConfig>,
    ),
    /// Whether the position settings in use were chosen in the app.
    position_in_app: bool,
    /// A radio test in progress (`diag.testStart`).
    test: Option<diag::TestSession>,
    /// Chat receipts between Aether DV stations (ADR-0011).
    receipts: receipts::Receipts,
    /// Work left unfinished by the previous run, picked up once the
    /// ports have had time to open.
    recovery: Option<recovery::Recovery>,
    /// Ratflectors added in the app.
    app_rfls: Vec<ratflectors::AppRatflector>,
    /// The profile the engine started from: ratflector changes are written
    /// to it (design note 14 §1.3).
    profile_path: Option<PathBuf>,
    /// End-to-end receipts for messages and files (ADR-0012).
    delivery: delivery::Delivery,
    /// Store-and-forward relaying of messages (design note 13).
    relay: relay::Relay,
}

impl Engine {
    fn publish(&mut self, topic: &'static str, data: Value) {
        self.cursor += 1;
        let _ = self.events.send(ApiEvent {
            cursor: self.cursor,
            topic,
            data,
        });
    }

    fn log(&mut self, level: &str, port: Option<&str>, msg: &str) {
        match level {
            "warn" | "error" => tracing::warn!(port, "{msg}"),
            "debug" => tracing::debug!(port, "{msg}"),
            _ => tracing::info!(port, "{msg}"),
        }
        if level != "debug" {
            let at = unix_ms();
            let id = self.store.log_event(at, level, "engine", port, msg).ok();
            self.publish(
                "engine.event",
                json!({ "id": id, "at": at, "level": level, "category": "engine", "portId": port, "message": msg }),
            );
        }
    }

    async fn send_frame(
        &mut self,
        port: &str,
        f: &Frame,
        enc: PayloadEncoding,
        prio: Priority,
        token: Option<i64>,
    ) -> Result<(), ApiError> {
        let bytes = to_wire(f, enc)?;
        let p = self
            .ports
            .get(port)
            .ok_or_else(|| ApiError::new(E_NOT_FOUND, format!("no port {port}")))?;
        p.tx.send(PortCmd::Send {
            bytes,
            priority: prio,
            token,
            link: None,
            receipts: Vec::new(),
        })
        .await
        .map_err(|_| ApiError::new(E_INTERNAL, "port stopped"))
    }

    async fn on_port_evt(&mut self, e: PortEvt) {
        match e {
            PortEvt::State {
                port,
                state,
                detail,
            } => {
                let reconnect = state == "ready"
                    && self
                        .ports
                        .get(&port)
                        .is_some_and(|p| matches!(p.state, "lost" | "absent"));
                if let Some(p) = self.ports.get_mut(&port) {
                    p.state = state;
                    p.detail = detail.clone();
                }
                if reconnect {
                    self.on_radio_reconnect(&port);
                }
                self.log(
                    "info",
                    Some(&port),
                    &format!(
                        "{state}{}",
                        detail
                            .as_deref()
                            .map(|d| format!(": {d}"))
                            .unwrap_or_default()
                    ),
                );
                self.publish(
                    "port.state",
                    json!({ "portId": port, "state": state, "detail": detail }),
                );
            }
            PortEvt::Frame { port, frame, ecc } => {
                let now = self.now();
                self.delivery_on_frame(&port, &frame, ecc);
                if !self.receipts_on_frame(&port, &frame, ecc).await {
                    self.log(
                        "debug",
                        Some(&port),
                        "resent chat line already shown; receipt sent again",
                    );
                    return;
                }
                let effects = self.station.on_frame(now, &port, &frame);
                let looped = frame
                    .src
                    .eq_ignore_ascii_case(self.station.callsign.as_bytes());
                for eff in effects {
                    self.apply(eff).await;
                }
                if !looped {
                    let cfg = self.port_arq_config(&port);
                    let effs = self.xfers.on_frame(now, &port, &frame, || cfg);
                    self.apply_xfer(effs).await;
                }
            }
            PortEvt::Outside { port, bytes } => {
                self.log(
                    "debug",
                    Some(&port),
                    &format!("{} bytes outside frames", bytes.len()),
                );
                // Only a radio emits position text outside frames (GPS-TX).
                if self.ports.get(&port).is_some_and(|p| p.kind == "serial") {
                    let found = self.scanners.entry(port.clone()).or_default().feed(&bytes);
                    for s in found {
                        self.on_position_text(&port, None, &s);
                    }
                }
            }
            PortEvt::Transmitted { port: _, token } => {
                self.receipt_on_transmitted(token);
                self.chat_state(token, "transmitted", None)
            }
            PortEvt::NotTransmitted {
                port: _,
                token,
                reason,
            } => {
                if self.receipt_on_not_transmitted(token) {
                    // An earlier copy went out: the line stays transmitted.
                    self.log(
                        "warn",
                        None,
                        &format!("chat line {token}: resend not transmitted: {reason}"),
                    );
                    self.republish_chat(token, None);
                } else {
                    self.chat_state(token, "failed", Some(reason))
                }
            }
            PortEvt::RadioMode {
                port,
                action,
                result,
            } => self.on_radio_mode(&port, action, result),
            PortEvt::Sched { port, report } => self.on_sched(port, report).await,
            PortEvt::TextSent { port, id, result } => self.on_text_sent(&port, &id, result),
            PortEvt::TextIn {
                port,
                from,
                to,
                body,
            } => {
                if let Some(f) = &from {
                    self.apply(Effect::Heard {
                        port: port.clone(),
                        callsign: f.clone(),
                    })
                    .await;
                }
                self.apply(Effect::Chat {
                    port,
                    src: from.unwrap_or_else(|| "?".into()),
                    dst: to.unwrap_or_else(|| aether_ddt2::session::CQCQCQ.into()),
                    kind: "text",
                    body,
                })
                .await;
            }
            PortEvt::FlmsgIn { port, wrap } => self.on_flmsg(&port, wrap),
            PortEvt::RouteCheck { port } => self.on_route_check(&port).await,
            PortEvt::Burst { port, air_ms, .. } => {
                // Transfer timers wait until the radio has taken the whole
                // burst (it can take several overs).
                let now = self.now();
                self.xfers.hold(&port, xfer::Hold::Write, now);
                self.on_burst(&port, air_ms)
            }
            PortEvt::Written {
                port,
                blocked_ms,
                last_air_ms,
            } => {
                if let Some(civ) = self
                    .ports
                    .get(&port)
                    .and_then(|p| p.link.as_ref())
                    .and_then(|l| l.civ_tx.as_ref())
                {
                    let _ = civ.send(crate::civ::CivReq::Quiet(false));
                }
                // The timers held since hand-off restart now, later by the
                // whole write. Below 250 ms it's just the serial line.
                self.on_written(&port, last_air_ms);
                let now = self.now();
                self.xfers.release(&port, xfer::Hold::Write, now);
                if blocked_ms >= 250 {
                    self.tap_event(&port, "write_wait", json!({ "ms": blocked_ms }));
                }
            }
        }
    }

    async fn apply(&mut self, eff: Effect) {
        match eff {
            Effect::Send {
                port,
                frame,
                encoding,
                delay_ms,
                broadcast,
            } => {
                if broadcast && !self.broadcast_allowed(&port) {
                    self.log(
                        "info",
                        Some(&port),
                        "broadcast request not answered (this port's scope, or the request came from the network)",
                    );
                    return;
                }
                let prio = if frame.session == aether_ddt2::session::id::CHAT {
                    Priority::Chat
                } else {
                    Priority::Control
                };
                if delay_ms == 0 {
                    let _ = self.send_frame(&port, &frame, encoding, prio, None).await;
                } else if let (Some(p), Ok(bytes)) =
                    (self.ports.get(&port), to_wire(&frame, encoding))
                {
                    let tx = p.tx.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        let _ = tx
                            .send(PortCmd::Send {
                                bytes,
                                priority: prio,
                                token: None,
                                link: None,
                                receipts: Vec::new(),
                            })
                            .await;
                    });
                }
            }
            Effect::Chat {
                port,
                src,
                dst,
                kind,
                body,
            } => {
                if kind == "raw" {
                    self.on_position_text(&port, Some(&src), &body);
                }
                let mut line = ChatLine {
                    id: 0,
                    port_id: Some(port),
                    direction: Direction::In,
                    src,
                    dst,
                    kind: kind.into(),
                    body,
                    at: unix_ms(),
                    tx_state: None,
                    frame_crc: None,
                    receipt_at: None,
                };
                match self.store.insert_chat(&line) {
                    Ok(id) => {
                        line.id = id;
                        self.publish("chat.line", chat_json(&line));
                    }
                    Err(e) => self.log("error", None, &format!("store: {e}")),
                }
            }
            Effect::Heard { port, callsign } => {
                let path_kind = self
                    .ports
                    .get(&port)
                    .map(|p| p.path_kind)
                    .unwrap_or("rf_unknown");
                let _ = self
                    .store
                    .station_heard(&callsign, &port, path_kind, unix_ms());
                self.relay_heard();
                self.publish(
                    "station.heard",
                    json!({ "callsign": callsign, "portId": port, "pathKind": path_kind }),
                );
            }
            Effect::Software { callsign, text } => {
                if text.starts_with("Aether DV") {
                    self.note_aether(&callsign);
                }
                let _ = self.store.station_software(&callsign, &text);
                self.publish(
                    "station.heard",
                    json!({ "callsign": callsign, "software": text }),
                );
            }
            Effect::Log { level, message } => self.log(level, None, &message),
        }
    }

    async fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Hello(r) => {
                let _ = r.send(Ok(json!({
                    "engineVersion": crate::station::VERSION, "apiVersion": crate::api::API_VERSION,
                    "profile": self.station.callsign, "uptimeMs": self.started.elapsed().as_millis() as u64,
                    "filesDir": self.files_dir,
                    "profilePath": self.profile_path,
                    "ownPosition": self.own_position.as_ref().map(|p| json!({ "lat": p.lat, "lon": p.lon, "comment": p.comment })),
                    "gps": self.gps.as_ref().map(positions::GpsState::json),
                })));
            }
            Cmd::Ports(r) => {
                let _ = r.send(Ok(self.ports_json()));
            }
            Cmd::RatflectorAdd { rfl, reply } => {
                let res = self.ratflector_add(rfl).await;
                let _ = reply.send(res);
            }
            Cmd::RatflectorEdit {
                id,
                host,
                tcp_port,
                password,
                reply,
            } => {
                let res = self.ratflector_edit(&id, host, tcp_port, password).await;
                let _ = reply.send(res);
            }
            Cmd::RatflectorRemove { id, reply } => {
                let res = self.ratflector_remove(&id).await;
                let _ = reply.send(res);
            }
            Cmd::RatflectorSetEnabled { id, enabled, reply } => {
                let res = self.ratflector_set_enabled(&id, enabled).await;
                let _ = reply.send(res);
            }
            Cmd::Ratflectors(reply) => {
                let _ = reply.send(Ok(self.app_ratflectors_list()));
            }
            Cmd::ChatSend {
                port,
                dst,
                body,
                reply,
            } => {
                let res = self.chat_send(port, dst, body).await;
                let _ = reply.send(res);
            }
            Cmd::ChatHistory { port, limit, reply } => {
                let res = self
                    .store
                    .chat_history(port.as_deref(), None, limit.min(1000))
                    .map(|v| {
                        // With the receipt state, as `chat.line` carries it:
                        // a reload must not turn "Waiting for receipt" or
                        // "No receipt" into plain "Transmitted".
                        Value::Array(
                            v.iter()
                                .map(|l| {
                                    let mut j = chat_json(l);
                                    self.receipt_fields(l.id, &mut j);
                                    j
                                })
                                .collect(),
                        )
                    })
                    .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()));
                let _ = reply.send(res);
            }
            Cmd::Stations(r) => {
                let res = self
                    .store
                    .stations()
                    .map(|v| Value::Array(v.into_iter().map(|(c, t, s, p)| json!({ "callsign": c, "lastHeard": t, "software": s, "portId": p })).collect()))
                    .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()));
                let _ = r.send(res);
            }
            Cmd::Ping {
                port,
                callsign,
                reply,
            } => {
                let (f, enc) = self.station.ping_frame(&callsign.to_ascii_uppercase());
                let res = self
                    .send_frame(&port, &f, enc, Priority::Chat, None)
                    .await
                    .map(|_| json!(true));
                let _ = reply.send(res);
            }
            Cmd::QueryCapabilities {
                port,
                callsign,
                reply,
            } => {
                self.rpc_job = self.rpc_job.wrapping_add(1);
                let (f, enc) = self
                    .station
                    .version_request(&callsign.to_ascii_uppercase(), self.rpc_job);
                let res = self
                    .send_frame(&port, &f, enc, Priority::Control, None)
                    .await
                    .map(|_| json!(true));
                let _ = reply.send(res);
            }
            Cmd::SetPieceBytes { port, bytes, reply } => {
                let res = match self.ports.get_mut(&port) {
                    None => Err(ApiError::new(E_NOT_FOUND, format!("no port {port}"))),
                    Some(p) if p.piece_bytes.is_none() => Err(ApiError::new(
                        E_INVALID,
                        "only DV slow data ports, and fast ports with piece_bytes set, send in pieces",
                    )),
                    Some(_) if !(64..=2048).contains(&bytes) => {
                        Err(ApiError::new(E_INVALID, "bytes must be 64 to 2048"))
                    }
                    Some(p) => {
                        p.piece_bytes = Some(bytes);
                        let _ = p.tx.send(PortCmd::PieceBytes(bytes)).await;
                        Ok(json!({ "pieceBytes": bytes }))
                    }
                };
                if res.is_ok() {
                    self.log(
                        "info",
                        Some(&port),
                        &format!("up to {bytes} bytes per transmission"),
                    );
                }
                let _ = reply.send(res);
            }
            Cmd::SetLink { port, mode, reply } => {
                let res = match (self.ports.get_mut(&port), LinkMode::parse(&mode)) {
                    (None, _) => Err(ApiError::new(E_NOT_FOUND, format!("no port {port}"))),
                    (Some(p), _) if p.link_mode.is_none() => Err(ApiError::new(
                        E_INVALID,
                        "only radio ports have a link mode",
                    )),
                    (_, None) => Err(ApiError::new(E_INVALID, "mode must be ecc or drats")),
                    (Some(p), Some(m)) => {
                        p.link_mode = Some(m);
                        let _ = p.tx.send(PortCmd::Link(m)).await;
                        Ok(json!({ "link": m.as_str() }))
                    }
                };
                if let Ok(v) = &res {
                    let msg = if v["link"] == "ecc" {
                        "sending error-corrected frames (Aether DV only)"
                    } else {
                        "sending D-RATS frames"
                    };
                    self.log("info", Some(&port), msg);
                }
                let _ = reply.send(res);
            }
            Cmd::SetChatSends { port, sends, reply } => {
                let res = match self.ports.get_mut(&port) {
                    None => Err(ApiError::new(E_NOT_FOUND, format!("no port {port}"))),
                    Some(p) if p.link_mode.is_none() => Err(ApiError::new(
                        E_INVALID,
                        "only radio ports ask for chat receipts",
                    )),
                    Some(_) if sends > MAX_CHAT_SENDS => {
                        Err(ApiError::new(E_INVALID, "sends must be 0 to 3"))
                    }
                    Some(p) => {
                        p.chat_sends = sends;
                        Ok(json!({ "chatSends": sends }))
                    }
                };
                if res.is_ok() {
                    let msg = match sends {
                        0 => "chat lines ask for no receipt".to_string(),
                        1 => "chat lines ask for a receipt, sent once".to_string(),
                        n => format!("chat lines ask for a receipt, sent up to {n} times"),
                    };
                    self.log("info", Some(&port), &msg);
                }
                let _ = reply.send(res);
            }
            Cmd::ChatResend { id, reply } => {
                let res = self.chat_resend(id).await;
                let _ = reply.send(res);
            }
            Cmd::ChatCancel { port, id, reply } => {
                let res = match self.ports.get(&port) {
                    None => Err(ApiError::new(E_NOT_FOUND, format!("no port {port}"))),
                    Some(p) => {
                        p.tx.send(PortCmd::Withdraw { token: id })
                            .await
                            .map(|_| json!({ "requested": true }))
                            .map_err(|_| ApiError::new(E_INTERNAL, "port stopped"))
                    }
                };
                let _ = reply.send(res);
            }
            Cmd::SendData {
                port,
                peer,
                name,
                data,
                confirm_reflector,
                reply,
            } => {
                // Base name only, whichever OS the client named it on.
                let name = name
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let res = if name.is_empty() {
                    Err(ApiError::new(E_INVALID, "the file needs a name"))
                } else if data.len() > MAX_SEND_DATA_BYTES {
                    Err(ApiError::new(
                        E_INVALID,
                        format!(
                            "file is larger than the {} MiB limit",
                            MAX_SEND_DATA_BYTES >> 20
                        ),
                    ))
                } else if let Err(e) = self.check_file_scope(&port, data.len(), confirm_reflector) {
                    Err(e)
                } else {
                    self.start_transfer(&port, &peer, Class::File, &name, &data, None)
                        .await
                };
                let _ = reply.send(res);
            }
            Cmd::SendFile {
                port,
                peer,
                path,
                confirm_reflector,
                reply,
            } => {
                let res = match std::fs::metadata(&path) {
                    Err(e) => Err(ApiError::new(
                        E_NOT_FOUND,
                        format!("{}: {e}", path.display()),
                    )),
                    Ok(m) if !m.is_file() => Err(ApiError::new(E_INVALID, "not a regular file")),
                    Ok(m) if m.len() > MAX_SEND_BYTES => Err(ApiError::new(
                        E_INVALID,
                        format!("file is larger than the {MAX_SEND_BYTES}-byte limit"),
                    )),
                    Ok(m)
                        if self
                            .check_file_scope(&port, m.len() as usize, confirm_reflector)
                            .is_err() =>
                    {
                        Err(self
                            .check_file_scope(&port, m.len() as usize, confirm_reflector)
                            .unwrap_err())
                    }
                    Ok(_) => match std::fs::read(&path) {
                        Err(e) => Err(ApiError::new(E_INVALID, format!("{}: {e}", path.display()))),
                        Ok(data) => {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            self.start_transfer(&port, &peer, Class::File, &name, &data, None)
                                .await
                        }
                    },
                };
                let _ = reply.send(res);
            }
            Cmd::Message(m, reply) => {
                let res = self.on_message_cmd(m).await;
                let _ = reply.send(res);
            }
            Cmd::Route(c, reply) => {
                let res = self.route_cmd(c).await;
                let _ = reply.send(res);
            }
            Cmd::RadioMode {
                port,
                set,
                confirm,
                reply,
            } => self.radio_mode_cmd(port, set, confirm, reply),
            Cmd::Position(c, reply) => {
                let res = self.on_position_cmd(c).await;
                let _ = reply.send(res);
            }
            Cmd::Diag(d, reply) => {
                let res = self.on_diag_cmd(d);
                let _ = reply.send(res);
            }
            Cmd::Log(c, reply) => {
                let res = self.on_log_cmd(c);
                let _ = reply.send(res);
            }
            Cmd::Transfers {
                include_finished,
                limit,
                reply,
            } => {
                let res = self
                    .store
                    .transfers(include_finished, limit)
                    .map(|v| {
                        Value::Array(
                            v.iter()
                                .map(|t| transfer_json(t, self.saved_files.get(&t.id)))
                                .collect(),
                        )
                    })
                    .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()));
                let _ = reply.send(res);
            }
            Cmd::CancelTransfer { id, reply } => {
                let key = self
                    .xfer_meta
                    .iter()
                    .find(|(_, m)| m.id == id)
                    .map(|(k, _)| *k);
                let res = match key.and_then(|k| self.xfers.cancel(k)) {
                    Some(effs) => {
                        self.apply_xfer(effs).await;
                        Ok(json!({ "id": id, "state": "failed", "stateReason": "cancelled" }))
                    }
                    None => self.cancel_stored_transfer(&id),
                };
                let _ = reply.send(res);
            }
        }
    }

    /// Every port, sorted by name, as `ports.list` gives them.
    fn ports_json(&self) -> Value {
        let mut v: Vec<Value> = self
            .ports
            .iter()
            .map(|(name, p)| json!({ "id": name, "name": name, "kind": p.kind, "pathKind": p.path_kind, "state": p.state, "detail": p.detail, "civ": p.civ.is_some(), "radioFastData": p.radio_fast, "pieceBytes": p.piece_bytes, "pieceBytesConfig": p.piece_bytes_config, "link": p.link_mode.map(LinkMode::as_str), "chatSends": p.link_mode.map(|_| p.chat_sends), "route": self.route_json(name), "channel": self.channel_json(name), "address": p.address, "login": p.login, "source": if p.from_app { "app" } else { "file" } }))
            .collect();
        v.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Value::Array(v)
    }

    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Transfer timers for a port: by its path, and longer through a
    /// repeater or reflector.
    fn port_arq_config(&self, port: &str) -> SenderConfig {
        let p = self.ports.get(port);
        let repeater = p
            .and_then(|p| p.link.as_ref())
            .is_some_and(|l| l.guard.route.scope != crate::route::Scope::Direct);
        arq_config(p.map_or("rf_slow", |p| p.path_kind), repeater)
    }

    /// An outgoing chat line changed state: republish the whole line
    /// (`chat.line` consumers upsert by id).
    fn chat_state(&mut self, id: i64, state: &str, reason: Option<String>) {
        let _ = self.store.set_chat_tx_state(id, state);
        match reason.as_deref() {
            Some("cancelled") => self.log(
                "info",
                None,
                &format!("chat line {id} cancelled before sending"),
            ),
            Some(r) => self.log(
                "warn",
                None,
                &format!("chat line {id} not transmitted: {r}"),
            ),
            None => {}
        }
        self.republish_chat(id, reason);
    }

    /// Publish an outgoing chat line again after a change.
    fn republish_chat(&mut self, id: i64, reason: Option<String>) {
        if let Ok(Some(line)) = self.store.chat_line(id) {
            let mut v = chat_json(&line);
            // Not stored (the schema has no reason column): live clients
            // can tell a cancelled line from a failed one.
            if let Some(r) = reason {
                v["txReason"] = json!(r);
            }
            self.receipt_fields(id, &mut v);
            self.publish("chat.line", v);
        }
    }

    async fn tick(&mut self) {
        self.recovery_tick().await;
        self.route_tick().await;
        self.receipts_tick().await;
        self.delivery_tick();
        self.relay_tick().await;
        self.access_check_tick();
        self.gps_beacon_tick().await;
        let effs = self.xfers.poll(self.now());
        self.apply_xfer(effs).await;
        self.xfers.reap();
    }

    fn transfer_row(&mut self, s: &Snapshot) -> TransferRow {
        let now = unix_ms();
        let meta = self
            .xfer_meta
            .entry(s.key)
            .or_insert_with(|| XferMeta::new(None));
        TransferRow {
            id: meta.id.clone(),
            message_id: meta.message_id.clone(),
            direction: if s.dir == Dir::Send {
                "send"
            } else {
                "receive"
            }
            .into(),
            protocol: s.class.protocol().into(),
            peer: s.peer.clone(),
            port_id: Some(s.port.clone()),
            filename: s.name.clone(),
            sha256: meta.sha256.clone(),
            total_bytes: s.wire_total as i64,
            wire_bytes: Some(s.wire_total as i64),
            block_size: s.block_size as i64,
            done_bytes: s.wire_done as i64,
            state: s.state.into(),
            state_reason: s.reason.clone(),
            retries: s.retries as i64,
            wrap_warning: s.wrap_warning,
            created_at: meta.created_at,
            updated_at: now,
            receipt_at: None,
            receipt_by: None,
        }
    }

    async fn apply_xfer(&mut self, effs: Vec<XEffect>) {
        for e in effs {
            match e {
                XEffect::Send {
                    port,
                    frame,
                    encoding,
                    priority,
                } => {
                    if let Err(err) = self
                        .send_frame(&port, &frame, encoding, priority, None)
                        .await
                    {
                        self.log(
                            "warn",
                            Some(&port),
                            &format!("transfer frame not sent: {}", err.message),
                        );
                    }
                }
                XEffect::Update(s) => {
                    let row = self.transfer_row(&s);
                    if let Err(err) = self.store.upsert_transfer(&row) {
                        self.log("error", None, &format!("store: {err}"));
                    }
                    if let Some(mid) = row.message_id.clone() {
                        self.on_message_transfer(&mid, &s);
                    }
                    if s.dir == Dir::Send && s.state == "done" && s.class == Class::File {
                        if let Some(sha) = &row.sha256 {
                            let obj =
                                delivery::Object::File(sha[..delivery::SHA_DIGITS].to_string());
                            self.delivery_awaits(&s.port, &s.peer, obj);
                        }
                    }
                    if matches!(s.state, "done" | "failed") {
                        let what = match (s.dir, s.state) {
                            (Dir::Send, "done") => format!("Sent {} to {}", s.name, s.peer),
                            (Dir::Receive, "done") => {
                                format!("Received {} from {}", s.name, s.peer)
                            }
                            (Dir::Send, _) => format!("Sending {} to {} failed", s.name, s.peer),
                            (Dir::Receive, _) => {
                                format!("Receiving {} from {} failed", s.name, s.peer)
                            }
                        };
                        let detail = s
                            .reason
                            .as_deref()
                            .map(|r| format!(" ({r})"))
                            .unwrap_or_default();
                        let level = if s.state == "failed" { "warn" } else { "info" };
                        self.log(
                            level,
                            Some(&s.port),
                            &format!("{what}{detail} [transfer {}]", row.id),
                        );
                        self.xfer_meta.remove(&s.key);
                    }
                    let saved = self.saved_files.get(&row.id);
                    self.publish("transfer.progress", transfer_json(&row, saved));
                }
                XEffect::Received {
                    key,
                    class,
                    port,
                    peer,
                    name,
                    data,
                } => {
                    let sha = Sha256::digest(&data)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>();
                    if let Some(m) = self.xfer_meta.get_mut(&key) {
                        m.sha256 = Some(sha.clone());
                    }
                    if class == Class::Form {
                        self.on_form_received(&port, &peer, &data);
                        continue;
                    }
                    match crate::inbox::save_unique(&self.files_dir, &name, &data) {
                        Ok(path) => {
                            self.log(
                                "info",
                                Some(&port),
                                &format!(
                                    "saved {name} from {peer} ({} bytes) to {}",
                                    data.len(),
                                    path.display()
                                ),
                            );
                            if let Some(id) = self.xfer_meta.get(&key).map(|m| m.id.clone()) {
                                self.publish(
                                    "transfer.saved",
                                    json!({ "id": id, "path": path, "bytes": data.len() }),
                                );
                                self.saved_files.insert(id, path);
                            }
                            if self.owes_receipt(&port, &peer, false, true) {
                                let r = delivery::Receipt {
                                    obj: delivery::Object::File(
                                        sha[..delivery::SHA_DIGITS].to_string(),
                                    ),
                                    by: self.station.callsign.clone(),
                                    at_secs: unix_ms() / 1000,
                                };
                                self.send_delivery_receipt(&port, &peer, &r);
                            }
                        }
                        Err(err) => self.log(
                            "error",
                            Some(&port),
                            &format!(
                                "cannot save {name} from {peer} in {}: {err}",
                                self.files_dir.display()
                            ),
                        ),
                    }
                }
                XEffect::Log { level, message } => self.log(level, None, &message),
            }
        }
    }

    fn check_peer(&self, port: &str, peer: &str) -> Result<String, ApiError> {
        let peer = peer.trim().to_ascii_uppercase();
        if !self.ports.contains_key(port) {
            return Err(ApiError::new(E_NOT_FOUND, format!("no port {port}")));
        }
        if peer == self.station.callsign {
            return Err(ApiError::new(E_SELF, "self-addressed traffic refused"));
        }
        if peer.len() < 3 || peer.len() > 8 || peer == aether_ddt2::session::CQCQCQ {
            return Err(ApiError::new(
                E_INVALID,
                "a transfer needs one station's callsign (3-8 characters)",
            ));
        }
        Ok(peer)
    }

    async fn start_transfer(
        &mut self,
        port: &str,
        peer: &str,
        class: Class,
        name: &str,
        content: &[u8],
        message_id: Option<String>,
    ) -> Result<Value, ApiError> {
        let peer = self.check_peer(port, peer)?;
        if self.is_text_port(port) {
            return Err(ApiError::new(
                E_INVALID,
                "a text port carries chat lines and ICS-213 messages only, not files",
            ));
        }
        let cfg = self.port_arq_config(port);
        let now = self.now();
        let (key, effs) = self
            .xfers
            .start_send(
                now,
                xfer::SendRequest {
                    port,
                    peer: &peer,
                    class,
                    name,
                    content,
                    cfg,
                },
            )
            .map_err(|e| ApiError::new(E_INVALID, e))?;
        let mut meta = XferMeta::new(message_id);
        // Names the object in its end-to-end receipt (ADR-0012).
        meta.sha256 = Some(
            Sha256::digest(content)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        );
        self.xfer_meta.insert(key, meta);
        self.apply_xfer(effs).await;
        let id = self
            .xfer_meta
            .get(&key)
            .map(|m| m.id.clone())
            .unwrap_or_default();
        Ok(self
            .store
            .transfers(true, 50)
            .ok()
            .and_then(|v| v.into_iter().find(|t| t.id == id))
            .map(|t| transfer_json(&t, self.saved_files.get(&t.id)))
            .unwrap_or(json!({ "id": id })))
    }

    async fn chat_send(
        &mut self,
        port: String,
        dst: String,
        body: String,
    ) -> Result<Value, ApiError> {
        let dst = dst.trim().to_ascii_uppercase();
        if !self.ports.contains_key(&port) {
            return Err(ApiError::new(E_NOT_FOUND, format!("no port {port}")));
        }
        if dst == self.station.callsign {
            return Err(ApiError::new(E_SELF, "self-addressed traffic refused"));
        }
        if dst.is_empty() || dst.len() > 8 {
            return Err(ApiError::new(
                E_INVALID,
                "destination must be CQCQCQ or a callsign of up to 8 characters",
            ));
        }
        let (frame, enc) = self.station.chat_frame(&dst, &body);
        // Check it encodes before storing the line.
        to_wire(&frame, enc)?;
        let mut line = ChatLine {
            id: 0,
            port_id: Some(port.clone()),
            direction: Direction::Out,
            src: self.station.callsign.clone(),
            dst,
            kind: "text".into(),
            body,
            at: unix_ms(),
            tx_state: Some("queued".into()),
            frame_crc: None,
            receipt_at: None,
        };
        line.id = self
            .store
            .insert_chat(&line)
            .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        self.chat_dispatch(&port, &line, frame, enc).await
    }

    /// Hands a stored outgoing line to its port, with a receipt request
    /// and any receipts owed to the station riding along.
    async fn chat_dispatch(
        &mut self,
        port: &str,
        line: &ChatLine,
        mut frame: Frame,
        enc: PayloadEncoding,
    ) -> Result<Value, ApiError> {
        let receipt = self.wants_receipt(port, &line.dst);
        if receipt {
            frame.seq = receipts::seq_for(line.id);
        }
        let bytes = to_wire(&frame, enc)?;
        if receipt {
            self.expect_receipt(line.id, port, &line.dst, frame.seq, bytes.clone());
        }
        // Receipts we owe this station ride with the line if they can.
        let receipts = self.receipts_to_ride(port, &line.dst, &bytes).await;
        let tx = self.ports[port].tx.clone();
        tx.send(PortCmd::Send {
            bytes,
            priority: Priority::Chat,
            token: Some(line.id),
            link: (!receipts.is_empty()).then_some(LinkMode::Ecc),
            receipts,
        })
        .await
        .map_err(|_| ApiError::new(E_INTERNAL, "port stopped"))?;
        let mut v = chat_json(line);
        self.receipt_fields(line.id, &mut v);
        self.publish("chat.line", v.clone());
        Ok(v)
    }
}

/// Start the engine and its ports. The API server is started separately.
pub fn start(cfg: &Config) -> Result<EngineHandle, String> {
    let store = Store::open(cfg.db.as_deref()).map_err(|e| format!("database: {e}"))?;
    let (evt_tx, mut evt_rx) = mpsc::channel::<PortEvt>(1024);
    let (civ_evt_tx, mut civ_evt_rx) = mpsc::channel::<(String, crate::civ::CivEvt)>(256);
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<Cmd>(256);
    let (events, _) = broadcast::channel::<ApiEvent>(1024);
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let mut ports = HashMap::new();
    let now = unix_ms();
    let mut start_notes: Vec<(String, String)> = Vec::new();
    // Ratflectors in a profile are the app's to edit (design note 14 §1.3):
    // the ratflector module opens them, after these ports. Without a file,
    // a disabled one is simply not started.
    let file_rfls: Vec<ratflectors::AppRatflector> = cfg
        .ports
        .iter()
        .filter(|_| cfg.source.is_some())
        .filter_map(ratflectors::AppRatflector::from_config)
        .collect();
    for pc in cfg.ports.iter().filter(|p| match p {
        PortConfig::Ratflector { disabled, .. } => cfg.source.is_none() && !disabled,
        _ => true,
    }) {
        // Repeater ports: the repeater chosen in the app, if the
        // configuration file's route hasn't changed since (docs/10 §4.12).
        let (route_now, book) = match pc {
            PortConfig::Serial {
                route: Some(rc),
                name,
                ..
            } if rc.via == "repeater" => {
                match rc
                    .repeater
                    .as_deref()
                    .map(|r| crate::favorites::Favorite::new(r, &rc.scope, None))
                {
                    Some(Ok(config)) => {
                        let key = crate::favorites::key(name);
                        let stored = store.setting(&key).ok().flatten();
                        let res = crate::favorites::resolve(stored.as_deref(), &config);
                        if let Ok(j) = serde_json::to_string(&res.routes) {
                            if stored.as_deref() != Some(j.as_str()) {
                                let _ = store.set_setting(&key, &j, now);
                            }
                        }
                        if let Some(n) = res.note {
                            start_notes.push((name.clone(), n));
                        } else if res.routes.active.is_some() {
                            start_notes.push((
                                name.clone(),
                                format!(
                                    "using {}, chosen in the app, instead of the configuration file's {}",
                                    res.current.label(),
                                    config.label()
                                ),
                            ));
                        }
                        (
                            res.current.route(),
                            Some(repeater::RouteBook {
                                routes: res.routes,
                                config,
                            }),
                        )
                    }
                    _ => (crate::route::Route::from_config(Some(rc)), None),
                }
            }
            PortConfig::Serial { route, .. } => {
                (crate::route::Route::from_config(route.as_ref()), None)
            }
            _ => (crate::route::Route::direct(), None),
        };
        let (tx, rx) = mpsc::channel::<PortCmd>(256);
        let tap = Tap::default();
        let civ_capable = matches!(pc, PortConfig::Serial { civ: Some(_), .. });
        let piece_bytes = match pc {
            PortConfig::Serial {
                mode, piece_bytes, ..
            } => crate::ports::piece_cap(mode, *piece_bytes),
            _ => None,
        };
        let (kind, path_kind, row_kind, profile) = match pc {
            PortConfig::Ratflector { .. } => ("ratflector", "internet", "ratflector", None),
            PortConfig::Packet { .. } => ("packet", "rf_packet", "radio_packet", None),
            PortConfig::Rpmi { .. } => ("rpmi", "rf_link", "modem_rpmi", None),
            PortConfig::Text { .. } => ("text", "rf_text", "modem_text", None),
            PortConfig::Serial { mode, profile, .. } => (
                "serial",
                if mode == "fast" { "rf_fast" } else { "rf_slow" },
                "radio_serial",
                Some(profile.clone()),
            ),
        };
        let row = PortRow {
            id: pc.name().into(),
            kind: row_kind.into(),
            name: pc.name().into(),
            enabled: true,
            profile_id: profile,
            device_ident: None,
            config_json: "{}".into(),
            mode_policy: if path_kind == "rf_fast" {
                "fast".into()
            } else {
                "slow".into()
            },
        };
        store
            .upsert_port(&row, now)
            .map_err(|e| format!("database: {e}"))?;
        match pc.clone() {
            PortConfig::Ratflector {
                name,
                host,
                tcp_port,
                password,
                ..
            } => {
                let params = RflParams {
                    tap: tap.clone(),
                    name,
                    host,
                    tcp_port,
                    password,
                    callsign: cfg.callsign.clone(),
                };
                tokio::spawn(run_ratflector(params, rx, evt_tx.clone()));
            }
            PortConfig::Serial {
                name,
                path,
                baud,
                mode,
                flow,
                route,
                piece_bytes,
                link,
                profile,
                dtr,
                rts,
                ..
            } => {
                let r = route_now.clone();
                let preset = match r.scope {
                    crate::route::Scope::Direct => PathPreset::Direct,
                    crate::route::Scope::Repeater => PathPreset::Repeater,
                    crate::route::Scope::Reflector => PathPreset::Reflector,
                };
                let rc = route.clone().unwrap_or_default();
                let piece_cap = crate::ports::piece_cap(&mode, piece_bytes);
                let params = SerialParams {
                    piece_cap,
                    tap: tap.clone(),
                    name,
                    path,
                    baud,
                    mode,
                    software_flow: flow == "software",
                    xonxoff: flow == "xonxoff",

                    preset,
                    tuning: Tuning {
                        holdoff_ms: rc.holdoff_ms,
                        jitter_ms: rc.jitter_ms,
                        voice_gap_ms: rc.voice_gap_ms,
                        min_gap_ms: rc.min_gap_ms,
                        max_over_ms: rc.max_over_ms,
                        duty_percent: rc.duty_percent,
                        duty_window_s: rc.duty_window_s,
                        piece_gap_ms: rc.piece_gap_ms,
                    },
                    infer_voice: route.as_ref().is_none_or(|r| r.infer_voice),
                    start_held: !crate::route::Guard::new(r.clone(), civ_capable, 30)
                        .gate(0)
                        .is_open(),
                    preflight: civ_capable && r.scope != crate::route::Scope::Direct,
                    link: LinkMode::parse(&link).unwrap_or(LinkMode::Ecc),
                    dtr: dtr.unwrap_or_else(|| crate::ports::wants_dtr(&profile)),
                    rts: rts.unwrap_or(false),
                };
                tokio::spawn(run_serial(params, rx, evt_tx.clone()));
            }
            PortConfig::Packet {
                name,
                protocol,
                host,
                tcp_port,
                serial,
                baud,
                agw_port,
                modem,
                digipeaters,
                txdelay_ms,
                link,
                repeater,
                ..
            } => {
                use crate::ports::packet::{packet_profile, run_packet, PacketParams, Transport};
                let transport = match (protocol.as_str(), host, serial) {
                    ("agwpe", Some(host), _) => Transport::AgwTcp {
                        host,
                        port: tcp_port.unwrap_or(8000),
                        radio: agw_port,
                    },
                    (_, _, Some(path)) => Transport::KissSerial { path, baud },
                    (_, host, None) => Transport::KissTcp {
                        host: host.unwrap_or_else(|| "127.0.0.1".into()),
                        port: tcp_port.unwrap_or(8001),
                    },
                };
                let params = PacketParams {
                    tap: tap.clone(),
                    name,
                    callsign: cfg.callsign.clone(),
                    transport,
                    digipeaters,
                    txdelay_ms,
                    profile: packet_profile(&modem, repeater),
                    link: LinkMode::parse(&link).unwrap_or(LinkMode::Ecc),
                };
                tokio::spawn(run_packet(params, rx, evt_tx.clone()));
            }
            PortConfig::Rpmi {
                name,
                modem,
                address,
                bandwidth,
                idle_s,
                listen,
            } => {
                use crate::ports::rpmi::{run_rpmi, Modem, RpmiParams};
                let params = RpmiParams {
                    tap: tap.clone(),
                    name,
                    callsign: cfg.callsign.clone(),
                    modem: Modem::from_config(&modem, address.as_deref())
                        .expect("checked when the configuration was read"),
                    bandwidth,
                    idle_ms: idle_s * 1000,
                    listen,
                    app: format!("Aether DV {}", crate::station::VERSION),
                };
                tokio::spawn(run_rpmi(params, rx, evt_tx.clone()));
            }
            PortConfig::Text {
                name,
                modem,
                address,
                mode,
            } => {
                use crate::ports::text::{run_text, TextModem, TextParams};
                let params = TextParams {
                    tap: tap.clone(),
                    name,
                    callsign: cfg.callsign.clone(),
                    modem: TextModem::from_config(&modem, address.as_deref(), &mode)
                        .expect("checked when the configuration was read"),
                    app: format!("Aether DV {}", crate::station::VERSION),
                };
                tokio::spawn(run_text(params, rx, evt_tx.clone()));
            }
        }
        let link_mode = match pc {
            PortConfig::Serial { link, .. } | PortConfig::Packet { link, .. } => {
                Some(LinkMode::parse(link).unwrap_or(LinkMode::Ecc))
            }
            _ => None,
        };
        let chat_sends = match pc {
            PortConfig::Serial { chat_sends, .. } | PortConfig::Packet { chat_sends, .. } => {
                *chat_sends
            }
            _ => 0,
        };
        let civ_model = match pc {
            PortConfig::Serial {
                civ: Some(c),
                profile,
                ..
            } => aether_civ::model(profile).map(|m| (c.clone(), m)),
            _ => None,
        };
        let link = match pc {
            PortConfig::Serial { route, .. } => {
                let r = route_now;
                let recheck = route.as_ref().map_or(30, |r| r.recheck_min);
                let guard = crate::route::Guard::new(r, civ_model.is_some(), recheck);
                let mut l = repeater::RadioLink::new(
                    guard,
                    route.as_ref().and_then(|r| r.answer_broadcast),
                );
                // Matches SerialParams::start_held.
                l.held_sent = Some(!l.guard.gate(0).is_open());
                l.book = book;
                if let Some((c, model)) = &civ_model {
                    l.civ_tx = Some(crate::civ::spawn(
                        crate::civ::SessionParams {
                            port: pc.name().to_string(),
                            path: c.path.clone(),
                            baud: c.baud,
                            model,
                            addr: c.addr_byte().unwrap_or(model.default_addr),
                            tap: tap.clone(),
                        },
                        tx.clone(),
                        civ_evt_tx.clone(),
                    ));
                }
                Some(l)
            }
            _ => None,
        };
        ports.insert(
            pc.name().to_string(),
            PortState {
                kind,
                path_kind,
                state: "starting",
                detail: None,
                tx,
                tap,
                civ: civ_model,
                radio_fast: None,
                link,
                piece_bytes,
                piece_bytes_config: piece_bytes,
                link_mode,
                chat_sends,
                address: match pc {
                    PortConfig::Ratflector { host, tcp_port, .. } => {
                        Some(ratflectors::address(host, *tcp_port))
                    }
                    _ => None,
                },
                login: matches!(
                    pc,
                    PortConfig::Ratflector {
                        password: Some(_),
                        ..
                    }
                ),
                from_app: false,
            },
        );
    }
    let files_dir = cfg
        .files_dir
        .clone()
        .unwrap_or_else(|| default_files_dir(&cfg.callsign, cfg.db.as_deref()));
    // Absolute, so the app can show a saved file whatever its working dir.
    let files_dir = std::path::absolute(&files_dir).unwrap_or(files_dir);
    let limits = xfer::Limits {
        max_wire_bytes: cfg.max_incoming_kib.saturating_mul(1024),
        ..xfer::Limits::default()
    };
    let capture_dir = cfg.capture_dir.clone().unwrap_or_else(|| match &cfg.db {
        Some(db) => db.with_file_name("captures"),
        None => std::env::temp_dir().join("aether-captures"),
    });
    let config_summary = json!({
        "callsign": cfg.callsign, "apiListen": cfg.api_listen, "db": cfg.db,
        "filesDir": files_dir, "captureDir": capture_dir, "captureAtStart": cfg.capture,
        "maxIncomingKib": cfg.max_incoming_kib,
        "ports": cfg.ports.iter().map(|p| match p {
            PortConfig::Ratflector { name, host, tcp_port, password, .. } => json!({
                "kind": "ratflector", "name": name, "host": host, "tcpPort": tcp_port,
                "password": password.as_ref().map(|_| "(set, not included)"),
            }),
            PortConfig::Serial { name, path, baud, profile, mode, flow, civ, route, link, chat_sends, .. } => json!({
                "kind": "serial", "name": name, "path": path, "baud": baud,
                "profile": profile, "mode": mode, "flow": flow, "link": link, "chatSends": chat_sends,
                "route": route.as_ref().map(|r| json!({ "via": r.via, "repeater": r.repeater, "scope": r.scope, "recheckMin": r.recheck_min, "inferVoice": r.infer_voice, "answerBroadcast": r.answer_broadcast })),
                "civ": civ.as_ref().map(|c| json!({ "path": c.path, "baud": c.baud, "addr": c.addr, "allowSet": c.allow_set })),
            }),
            PortConfig::Text { name, modem, address, mode } => json!({
                "kind": "text", "name": name, "modem": modem, "address": address, "mode": mode,
            }),
            PortConfig::Rpmi { name, modem, address, bandwidth, idle_s, listen } => json!({
                "kind": "rpmi", "name": name, "modem": modem, "address": address,
                "bandwidth": bandwidth, "idleS": idle_s, "listen": listen,
            }),
            PortConfig::Packet { name, protocol, host, tcp_port, serial, agw_port, modem, digipeaters, link, repeater, .. } => json!({
                "kind": "packet", "name": name, "protocol": protocol, "host": host, "tcpPort": tcp_port,
                "serial": serial, "agwPort": agw_port, "modem": modem, "digipeaters": digipeaters,
                "link": link, "repeater": repeater,
            }),
        }).collect::<Vec<_>>(),
    });
    let (gps_tx, mut gps_rx) = mpsc::channel::<(u64, crate::gps::GpsEvt)>(64);
    // Stations whose version reply said Aether DV (ADR-0012).
    let known_aether: Vec<String> = store
        .stations()
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, _, sw, _)| sw.as_deref().is_some_and(|t| t.starts_with("Aether DV")))
        .map(|(c, ..)| c)
        .collect();
    let mut engine = Engine {
        evt_tx: evt_tx.clone(),
        scanners: HashMap::new(),
        gps: None,
        own_position: None,
        gps_task: None,
        gps_gen: 0,
        gps_tx,
        position_file: (cfg.gps.clone(), cfg.position.clone()),
        position_in_app: false,
        test: None,
        capture_dir,
        config_summary,
        xfers: Transfers::new(&cfg.callsign, limits),
        xfer_meta: HashMap::new(),
        saved_files: HashMap::new(),
        files_dir,
        station: Station::new(&cfg.callsign, seed),
        store,
        ports,
        events: events.clone(),
        cursor: 0,
        started: Instant::now(),
        rpc_job: 0,
        receipts: receipts::Receipts::new(cfg.receipt_wait_s),
        recovery: None,
        app_rfls: Vec::new(),
        profile_path: cfg.source.clone(),
        delivery: delivery::Delivery::new(cfg.receipt_wait_s, known_aether),
        relay: relay::Relay::default(),
    };
    engine.open_app_ratflectors(file_rfls);
    engine.load_relay_settings();
    for (port, note) in start_notes {
        engine.log("info", Some(&port), &note);
    }
    engine.check_radio_modes_at_start();
    if cfg.capture {
        let names: Vec<String> = engine.ports.keys().cloned().collect();
        for n in names {
            if let Err(e) = engine.start_capture(&n) {
                engine.log(
                    "error",
                    Some(&n),
                    &format!("capture not started: {}", e.message),
                );
            }
        }
    }
    engine.load_position_settings();
    engine.recovery_at_start();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => engine.tick().await,
                Some(e) = evt_rx.recv() => engine.on_port_evt(e).await,
                Some((port, e)) = civ_evt_rx.recv() => engine.on_civ_evt(port, e).await,
                Some((gen, e)) = gps_rx.recv() => {
                    if gen == engine.gps_gen {
                        engine.on_gps(e);
                    }
                }
                c = cmd_rx.recv() => match c {
                    Some(c) => engine.on_cmd(c).await,
                    None => break,
                },
            }
        }
    });
    Ok(EngineHandle {
        cmd: cmd_tx,
        events,
    })
}
