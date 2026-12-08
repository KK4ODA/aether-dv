//! Position reports: received in chat lines (NMEA style or DPRS), or
//! emitted by the radio itself outside frames (GPS-TX); and our own fixed
//! position, sent only when asked.

use aether_geo::{Fix, Format, Report};

use crate::config::{GpsConfig, GpsSource, PositionConfig};
use crate::gps::GpsEvt;

/// A GPS fix older than this is not sent.
pub const FIX_FRESH_MS: i64 = 120_000;
/// An automatic beacon goes out only after moving this far.
pub const BEACON_MOVE_M: f64 = 200.0;
/// The app hears about a new fix at most this often.
const FIX_PUBLISH_MS: i64 = 5_000;

/// The live position from `[gps]`.
#[derive(Debug)]
pub struct GpsState {
    pub cfg: GpsConfig,
    /// Latest fix and when it arrived (unix ms).
    pub fix: Option<(Fix, i64)>,
    /// "starting", "waiting" (for the phone), "fix", "nofix" or "down".
    pub state: &'static str,
    /// Why, in words (for "nofix" and "down").
    pub why: String,
    /// The connected device or sender ("COM9 @ 4800", "tcp from
    /// 172.20.10.1"), while connected.
    pub device: Option<String>,
    published_at: i64,
    /// Last automatic beacon: where and when.
    beacon: Option<(f64, f64, i64)>,
    /// No beacon attempt before this (after one failed).
    beacon_retry_at: i64,
}

impl GpsState {
    pub fn new(cfg: GpsConfig) -> Self {
        GpsState {
            cfg,
            fix: None,
            state: "starting",
            why: String::new(),
            device: None,
            published_at: 0,
            beacon: None,
            beacon_retry_at: 0,
        }
    }

    pub fn fresh(&self, now: i64) -> Option<&Fix> {
        self.fix
            .as_ref()
            .filter(|(_, at)| now - at <= FIX_FRESH_MS)
            .map(|(f, _)| f)
    }

    pub fn json(&self) -> Value {
        // Where the phone should send, when it sends to us.
        let inbound = match self.cfg.mode() {
            Ok(GpsSource::Listen(a)) => Some(("tcp", a, None)),
            Ok(GpsSource::Udp { bind, group }) => Some(("udp", bind, group)),
            Ok(GpsSource::WebSocket(a)) => Some(("websocket", a, None)),
            _ => None,
        };
        let inbound = inbound.map(|(proto, a, group)| {
            let here: Vec<String> = if a.ip().is_unspecified() {
                crate::gps::local_ipv4()
                    .iter()
                    .map(|ip| ip.to_string())
                    .collect()
            } else {
                vec![a.ip().to_string()]
            };
            json!({ "proto": proto, "port": a.port(), "here": here,
                    "group": group.map(|g| g.to_string()) })
        });
        json!({
            "source": self.cfg.source(),
            "inbound": inbound,
            "state": self.state,
            "why": self.why,
            "device": self.device,
            "beaconMin": self.cfg.beacon_min,
            "comment": self.cfg.comment,
            "fix": self.fix.as_ref().map(|(f, at)| json!({
                "lat": f.lat, "lon": f.lon, "altM": f.alt_m, "courseDeg": f.course_deg,
                "speedKmh": f.speed_kmh, "at": at,
            })),
        })
    }
}
use aether_store::PositionRow;

use super::*;

#[derive(Debug)]
pub enum PosCmd {
    /// History of one station, or the latest of every station.
    List {
        callsign: Option<String>,
        since: Option<i64>,
    },
    /// Send our configured position on `port` as `dprs` (default) or `nmea`.
    Send {
        port: String,
        format: Option<String>,
    },
    /// The position settings in use, and what the app needs to edit them.
    Settings,
    /// Use these `[gps]` and `[position]` (JSON, or null for none) instead
    /// of the configuration file's, until the file's change.
    Configure { gps: Value, position: Value },
    /// Back to the configuration file's settings.
    Reset,
}

/// Settings key for position settings chosen in the app.
const POSITION_KEY: &str = "position.app";

/// What `position.configure` stores: the settings, and the configuration
/// file's sections they replace (so a change to the file wins).
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPosition {
    gps: Option<GpsConfig>,
    position: Option<PositionConfig>,
    file: Value,
}

/// A section from the app: null for none; null fields left out so the
/// defaults apply.
fn section<T: serde::de::DeserializeOwned>(v: Value, name: &str) -> Result<Option<T>, ApiError> {
    let v = match v {
        Value::Null => return Ok(None),
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, x)| !x.is_null()).collect()),
        _ => {
            return Err(ApiError::new(
                E_INVALID,
                format!("{name} must be an object or null"),
            ))
        }
    };
    serde_json::from_value(v)
        .map(Some)
        .map_err(|e| ApiError::new(E_INVALID, format!("{name}: {e}")))
}

fn position_json(p: &PositionRow) -> Value {
    json!({
        "callsign": p.callsign, "receivedAt": p.received_at, "lat": p.lat, "lon": p.lon,
        "altM": p.alt_m, "courseDeg": p.course, "speedKmh": p.speed_kmh, "symbol": p.symbol,
        "comment": p.comment, "sourceFmt": p.source_fmt,
    })
}

impl Engine {
    /// Parse a possible position sentence. `from` is the sending station
    /// for chat lines, `None` for text the radio emitted itself.
    pub(super) fn on_position_text(&mut self, port: &str, from: Option<&str>, text: &str) {
        let origin = from.unwrap_or("the radio");
        match aether_geo::parse(text) {
            None => {}
            Some(Err(e)) => self.log(
                "info",
                Some(port),
                &format!("position report from {origin} not used: {e}"),
            ),
            Some(Ok(p)) => {
                let now = unix_ms();
                let fix_time = p.fix_utc_secs.map(|s| {
                    // Time of day only: take the most recent such instant.
                    let day = now.div_euclid(86_400_000) * 86_400_000;
                    let t = day + s as i64 * 1000;
                    if t > now + 60_000 {
                        t - 86_400_000
                    } else {
                        t
                    }
                });
                let row = PositionRow {
                    callsign: p.station.to_ascii_uppercase(),
                    port_id: Some(port.to_string()),
                    received_at: now,
                    fix_time,
                    lat: p.lat,
                    lon: p.lon,
                    alt_m: p.alt_m,
                    course: p.course_deg,
                    speed_kmh: p.speed_kmh,
                    symbol: p.symbol.clone(),
                    comment: Some(p.comment.clone()).filter(|c| !c.is_empty()),
                    source_fmt: p.format.as_str().into(),
                    raw: Some(text.trim_end().to_string()),
                };
                match self.store.insert_position(&row) {
                    Ok(_) => self.publish("station.position", position_json(&row)),
                    Err(e) => self.log("error", Some(port), &format!("store position: {e}")),
                }
            }
        }
    }

    pub(super) async fn on_position_cmd(&mut self, c: PosCmd) -> Result<Value, ApiError> {
        match c {
            PosCmd::List { callsign, since } => self
                .store
                .positions(callsign.map(|c| c.to_ascii_uppercase()).as_deref(), since)
                .map(|v| Value::Array(v.iter().map(position_json).collect()))
                .map_err(|e| ApiError::new(E_INTERNAL, e.to_string())),
            PosCmd::Send { port, format } => self.send_position(&port, format.as_deref()).await,
            PosCmd::Settings => Ok(self.position_settings_json(true)),
            PosCmd::Configure { gps, position } => self.configure_position(gps, position),
            PosCmd::Reset => {
                let _ = self.store.delete_setting(POSITION_KEY);
                let (g, p) = self.position_file.clone();
                self.log(
                    "info",
                    None,
                    "position: using the configuration file's settings",
                );
                self.apply_position(g, p, false);
                Ok(self.position_settings_json(true))
            }
        }
    }

    fn position_file_json(&self) -> Value {
        json!({ "gps": self.position_file.0, "position": self.position_file.1 })
    }

    fn port_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.ports.keys().cloned().collect();
        v.sort();
        v
    }

    /// At start: the settings chosen in the app, unless the configuration
    /// file's `[gps]` or `[position]` changed since they were saved.
    pub(super) fn load_position_settings(&mut self) {
        let (mut gps, mut position) = self.position_file.clone();
        let mut in_app = false;
        if let Some(text) = self.store.setting(POSITION_KEY).ok().flatten() {
            let names = self.port_names();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            match serde_json::from_str::<SavedPosition>(&text) {
                Ok(s) if s.file != self.position_file_json() => {
                    let _ = self.store.delete_setting(POSITION_KEY);
                    self.log(
                        "info",
                        None,
                        "position: [gps] or [position] in the configuration file changed, so the file's settings replace the ones chosen in the app",
                    );
                }
                Ok(s) => match s.gps.as_ref().map(|g| g.check(&names)) {
                    Some(Err(m)) => self.log(
                        "warn",
                        None,
                        &format!("position: the GPS settings chosen in the app no longer fit ({m}); using the configuration file's"),
                    ),
                    _ => {
                        (gps, position, in_app) = (s.gps, s.position, true);
                        self.log("info", None, "position: using the settings chosen in the app");
                    }
                },
                Err(_) => {
                    let _ = self.store.delete_setting(POSITION_KEY);
                }
            }
        }
        self.apply_position(gps, position, in_app);
    }

    /// Use these settings now: stops the old GPS reader, starts the new.
    fn apply_position(
        &mut self,
        gps: Option<GpsConfig>,
        position: Option<PositionConfig>,
        in_app: bool,
    ) {
        self.gps_task = None;
        self.gps_gen += 1;
        self.own_position = position;
        self.position_in_app = in_app;
        self.gps = gps.map(GpsState::new);
        if let Some(g) = &self.gps {
            let msg = format!("GPS: reading {}", g.cfg.source());
            self.gps_task = crate::gps::spawn(&g.cfg, self.gps_gen, self.gps_tx.clone());
            self.log("info", None, &msg);
        }
        self.publish("position.settings", self.position_settings_json(false));
        let status = self.gps.as_ref().map_or(Value::Null, GpsState::json);
        self.publish("gps.status", status);
    }

    fn configure_position(&mut self, gps: Value, position: Value) -> Result<Value, ApiError> {
        let gps: Option<GpsConfig> = section(gps, "gps")?;
        let position: Option<PositionConfig> = section(position, "position")?;
        let names = self.port_names();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some(g) = &gps {
            g.check(&names)
                .map_err(|m| ApiError::new(E_INVALID, format!("gps: {m}")))?;
        }
        if let Some(p) = &position {
            p.check()
                .map_err(|m| ApiError::new(E_INVALID, format!("position: {m}")))?;
        }
        let saved = SavedPosition {
            gps: gps.clone(),
            position: position.clone(),
            file: self.position_file_json(),
        };
        let text =
            serde_json::to_string(&saved).map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        self.store
            .set_setting(POSITION_KEY, &text, unix_ms())
            .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        self.log("info", None, "position: settings saved in the app");
        self.apply_position(gps, position, true);
        Ok(self.position_settings_json(true))
    }

    /// The settings in use; with `full`, also this computer's addresses
    /// and serial ports (slower; only on request).
    pub(super) fn position_settings_json(&self, full: bool) -> Value {
        let mut v = json!({
            "gps": self.gps.as_ref().map(|g| &g.cfg),
            "position": self.own_position,
            "chosenInApp": self.position_in_app,
            "file": self.position_file_json(),
            "ports": self.port_names(),
        });
        if full {
            let radio_paths: Vec<Value> = self.config_summary["ports"]
                .as_array()
                .map(|a| a.iter().filter_map(|p| p.get("path").cloned()).collect())
                .unwrap_or_default();
            v["here"] = json!(crate::gps::local_ipv4()
                .iter()
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>());
            v["serialPorts"] = json!(crate::gps::serial_ports()
                .into_iter()
                .map(|(name, what)| json!({ "name": name, "what": what }))
                .collect::<Vec<_>>());
            v["radioPaths"] = Value::Array(radio_paths);
        }
        v
    }
}

/// Our position as it would be sent now.
struct OwnPos {
    lat: f64,
    lon: f64,
    alt_m: Option<f64>,
    symbol: String,
    comment: String,
    /// "gps" (live fix) or "manual" (`[position]`).
    source: &'static str,
}

impl Engine {
    /// What we would send as our position now: a fresh GPS fix, else the
    /// configured `[position]`.
    fn position_now(&self) -> Result<OwnPos, ApiError> {
        let fixed = self.own_position.as_ref();
        if let Some(g) = &self.gps {
            if let Some(f) = g.fresh(unix_ms()) {
                let comment = g
                    .cfg
                    .comment
                    .clone()
                    .or_else(|| fixed.map(|p| p.comment.clone()))
                    .unwrap_or_else(|| "Aether DV".into());
                return Ok(OwnPos {
                    lat: f.lat,
                    lon: f.lon,
                    alt_m: f.alt_m,
                    symbol: g.cfg.symbol.clone(),
                    comment,
                    source: "gps",
                });
            }
        }
        match (fixed, &self.gps) {
            (Some(p), _) => Ok(OwnPos {
                lat: p.lat,
                lon: p.lon,
                alt_m: p.alt_m,
                symbol: p.symbol.clone(),
                comment: p.comment.clone(),
                source: "manual",
            }),
            (None, Some(g)) => Err(ApiError::new(
                E_INVALID,
                format!(
                    "no GPS fix in the last {} s ({}) and no [position] in the configuration",
                    FIX_FRESH_MS / 1000,
                    if g.why.is_empty() {
                        g.cfg.source()
                    } else {
                        g.why.clone()
                    }
                ),
            )),
            (None, None) => Err(ApiError::new(
                E_INVALID,
                "no [position] or [gps] in the configuration",
            )),
        }
    }

    /// Send our position to everyone on `port` as `dprs` (default) or `nmea`.
    pub(super) async fn send_position(
        &mut self,
        port: &str,
        format: Option<&str>,
    ) -> Result<Value, ApiError> {
        let OwnPos {
            lat,
            lon,
            alt_m,
            symbol,
            comment,
            source,
        } = self.position_now()?;
        if !self.ports.contains_key(port) {
            return Err(ApiError::new(E_NOT_FOUND, format!("no port {port}")));
        }
        let fmt = match format.unwrap_or("dprs") {
            "dprs" => Format::Dprs,
            "nmea" => Format::Nmea,
            f => {
                return Err(ApiError::new(
                    E_INVALID,
                    format!("format must be dprs or nmea, not {f}"),
                ))
            }
        };
        let now = unix_ms();
        let report = Report {
            station: &self.station.callsign,
            lat,
            lon,
            alt_m,
            symbol: &symbol,
            comment: &comment,
            utc_secs: (now.rem_euclid(86_400_000) / 1000) as u32,
        };
        let text = match fmt {
            Format::Dprs => aether_geo::format_dprs(&report),
            Format::Nmea => aether_geo::format_nmea(&report),
        };
        let (frame, enc) = self.station.chat_frame(aether_ddt2::session::CQCQCQ, &text);
        self.send_frame(port, &frame, enc, Priority::Chat, None)
            .await?;
        let row = PositionRow {
            callsign: self.station.callsign.clone(),
            port_id: Some(port.to_string()),
            received_at: now,
            fix_time: Some(now),
            lat,
            lon,
            alt_m,
            course: None,
            speed_kmh: None,
            symbol: Some(symbol),
            comment: Some(comment),
            source_fmt: source.into(),
            raw: Some(text.trim_end().to_string()),
        };
        let _ = self.store.insert_position(&row);
        self.publish("station.position", position_json(&row));
        Ok(json!({ "portId": port, "format": fmt.as_str(), "text": text, "source": source }))
    }

    pub(super) fn on_gps(&mut self, e: GpsEvt) {
        let Some(g) = self.gps.as_mut() else {
            return;
        };
        let now = unix_ms();
        let before = (g.state, g.why.clone());
        match e {
            GpsEvt::Up(src) => {
                g.state = "nofix";
                g.why = format!("{src}: waiting for a fix");
                g.device = Some(src);
            }
            GpsEvt::Fix(f) => {
                g.state = "fix";
                g.why.clear();
                g.fix = Some((f, now));
            }
            GpsEvt::Waiting(why) => {
                g.state = "waiting";
                g.why = why;
                g.device = None;
            }
            GpsEvt::NoFix(why) => {
                g.state = "nofix";
                g.why = why;
            }
            GpsEvt::Down(why) => {
                g.state = "down";
                g.why = why;
                g.device = None;
            }
        }
        let changed = before != (g.state, g.why.clone());
        if !changed && now - g.published_at < FIX_PUBLISH_MS {
            return;
        }
        g.published_at = now;
        let v = g.json();
        let note = match g.state {
            "fix" => g
                .fix
                .as_ref()
                .map(|(f, _)| format!("GPS fix: {:.5}, {:.5}", f.lat, f.lon)),
            "down" | "waiting" => Some(format!("GPS: {}", g.why)),
            _ => Some(format!("GPS: no fix yet ({})", g.why)),
        };
        let level = if g.state == "down" { "warn" } else { "info" };
        self.publish("gps.status", v);
        if changed {
            if let Some(n) = note {
                self.log(level, None, &n);
            }
        }
    }

    /// Automatic beacon (`beacon_min`): when the interval has passed and we
    /// have moved `BEACON_MOVE_M` since the last one (the first goes out at
    /// the first fix).
    pub(super) async fn gps_beacon_tick(&mut self) {
        let now = unix_ms();
        let Some(g) = &self.gps else {
            return;
        };
        let (Some(min), Some(f)) = (g.cfg.beacon_min, g.fresh(now)) else {
            return;
        };
        if now < g.beacon_retry_at {
            return;
        }
        if let Some((lat, lon, at)) = g.beacon {
            let moved_m = aether_geo::distance_km(lat, lon, f.lat, f.lon) * 1000.0;
            if now - at < (min * 60_000) as i64 || moved_m < BEACON_MOVE_M {
                return;
            }
        }
        let (lat, lon) = (f.lat, f.lon);
        let port = g.cfg.port.clone().or_else(|| {
            (self.ports.len() == 1)
                .then(|| self.ports.keys().next().cloned())
                .flatten()
        });
        let Some(port) = port else {
            return;
        };
        let sent = self.send_position(&port, None).await;
        let Some(g) = self.gps.as_mut() else {
            return;
        };
        match sent {
            Ok(_) => g.beacon = Some((lat, lon, now)),
            Err(e) => {
                g.beacon_retry_at = now + 60_000;
                let msg = format!("position beacon not sent: {}", e.message);
                self.log("warn", Some(&port), &msg);
            }
        }
    }
}
