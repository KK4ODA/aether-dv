//! Engine configuration (TOML).
//!
//! ```toml
//! callsign = "KK4ODA"
//! db = "aether.db"                 # optional; in-memory if absent
//! api_listen = "127.0.0.1:7373"
//! files_dir = "received"           # optional; default "received" next to the DB
//! max_incoming_kib = 4096          # optional; largest incoming transfer (compressed)
//! capture = false                  # optional; capture every port's traffic from start
//! capture_dir = "captures"         # optional; default "captures" next to the DB
//! receipt_wait_s = 45              # optional; wait for a chat receipt before resending
//!
//! [position]                       # optional; sent when you ask (Stations > Send my position)
//! lat = 33.749
//! lon = -84.388
//! comment = "EOC"
//! symbol = "/-"
//!
//! # [position] and [gps] can also be set in the app (My position); those
//! # settings are used until these sections change in this file.
//! [gps]                            # optional; a live position instead of [position]
//! serial = "COM9"                  # a USB or serial GPS (NMEA); baud = 4800 (default) or 9600
//! # Or one of these, from a phone app such as GPS2IP (see docs/gps.md):
//! # tcp = "172.20.10.1:11123"      # connect to the phone (GPS2IP Socket; this is the
//! #                                #   iPhone's address on its Personal Hotspot)
//! # listen = 11123                 # the phone connects here (GPS2IP TCP Client)
//! # udp = 11123                    # the phone sends here (GPS2IP UDP Client, TAIP UDP Server)
//! # group = "239.255.1.1"          #   with udp: join this group (GPS2IP UDP Push - Multicast)
//! # websocket = 11124              # the phone connects to ws://this-computer:11124/
//! # beacon_min = 10                # send our position every N minutes, after moving 200 m
//! # port = "TM-D750"               # where beacons go (default: the only port)
//! symbol = "/>"                    # APRS symbol for the live position (default car)
//! # comment = "Mobile"             # default: [position] comment, or "Aether DV"
//!
//! [[port]]
//! kind = "ratflector"
//! name = "sewx"
//! host = "sewx.ratflector.com"
//! tcp_port = 9000
//! # password = "..."               # only for ratflectors that require it
//!
//! [[port]]
//! kind = "serial"
//! name = "IC-9700"
//! path = "/dev/serial/by-id/usb-Icom_Inc._IC-9700_...-if01"
//! baud = 9600
//! profile = "icom-ic9700"
//! mode = "slow"                     # slow | fast (radio setting must match)
//! flow = "xonxoff"                  # xonxoff (default) | none | software, see below
//! piece_bytes = 180                 # optional; most bytes per over (slow: default 180; fast: no limit unless set)
//! link = "ecc"                      # ecc (default) | drats, see below
//! chat_sends = 1                    # 0 (no receipts) to 3; most sends of a chat line
//! rts = true                        # optional; raise RTS on open (dtr likewise; Windows leaves both low)
//!
//! [port.route]                      # optional; without it the port is direct (simplex)
//! via = "repeater"                  # direct | repeater
//! repeater = "W4DOC B"              # call sign + module (R1)
//! scope = "repeater"                # repeater (default) | reflector
//! ```

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub callsign: String,
    pub db: Option<PathBuf>,
    #[serde(default = "default_api")]
    pub api_listen: String,
    /// Where the API token is written (default: next to the DB, or a temp dir).
    pub token_file: Option<PathBuf>,
    /// Received files and forms (default: `received/` next to the DB, or a
    /// temp dir without a DB).
    pub files_dir: Option<PathBuf>,
    /// Largest incoming legacy transfer, in KiB of zlib stream.
    #[serde(default = "default_max_incoming")]
    pub max_incoming_kib: u32,
    /// Start a wire capture (`.aecap`) on every port at start-up.
    #[serde(default)]
    pub capture: bool,
    /// Where captures and support bundles go.
    pub capture_dir: Option<PathBuf>,
    /// How long to wait for an Aether DV station's chat receipt, after
    /// our transmission ends, before sending the line again (ADR-0011).
    #[serde(default = "default_receipt_wait")]
    pub receipt_wait_s: u64,
    /// This station's fixed position, sent on request
    /// (`stations.sendPosition`), and the fallback when `[gps]` has no fix.
    pub position: Option<PositionConfig>,
    /// A live position from a GPS receiver or an NMEA stream.
    pub gps: Option<GpsConfig>,
    #[serde(default, rename = "port")]
    pub ports: Vec<PortConfig>,
    /// The file this configuration was read from, if any (set by the
    /// caller). Ratflector changes made in the app are written back to it
    /// (design note 14 §1.3).
    #[serde(skip)]
    pub source: Option<PathBuf>,
}

/// A CI-V port for reading (and, if allowed, setting) the radio's DV Fast
/// Data setting. Only this configured path is ever opened (no probing).
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CivConfig {
    pub path: String,
    #[serde(default = "default_civ_baud")]
    pub baud: u32,
    /// Radio CI-V address in hex (e.g. "A2"); default from the profile.
    pub addr: Option<String>,
    /// Allow `ports.setRadioMode` to change the radio (default: read only).
    #[serde(default)]
    pub allow_set: bool,
}

impl CivConfig {
    pub fn addr_byte(&self) -> Option<u8> {
        self.addr
            .as_deref()
            .and_then(|a| u8::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok())
    }
}

/// How a radio port reaches other stations (docs/10 §4.1). Advanced
/// timing fields override the preset for `via` + `scope`.
#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct RouteConfig {
    #[serde(default = "default_via")]
    pub via: String,
    /// The repeater (R1): call sign and module, e.g. "W4DOC B".
    pub repeater: Option<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    /// Minutes after which an operator-confirmed route must be confirmed
    /// again if nothing was sent (radios without CI-V route reads).
    #[serde(default = "default_recheck_min")]
    pub recheck_min: u32,
    /// Treat relayed D-PRS/NMEA slow data as a voice user on the air.
    #[serde(default = "default_true")]
    pub infer_voice: bool,
    /// Answer broadcast pings and echo requests. Default: on except in
    /// reflector scope.
    pub answer_broadcast: Option<bool>,
    pub holdoff_ms: Option<u64>,
    pub jitter_ms: Option<u64>,
    pub voice_gap_ms: Option<u64>,
    pub min_gap_ms: Option<u64>,
    pub max_over_ms: Option<u64>,
    pub duty_percent: Option<u32>,
    pub duty_window_s: Option<u64>,
    /// Pause between the overs of one transmission, after the last over's
    /// estimated air time (default 400 ms direct, 3500 ms through a
    /// repeater or reflector).
    pub piece_gap_ms: Option<u64>,
}

fn default_via() -> String {
    "direct".into()
}
fn default_scope() -> String {
    "repeater".into()
}
fn default_recheck_min() -> u32 {
    30
}
fn default_true() -> bool {
    true
}

impl RouteConfig {
    pub fn validate(&self, port: &str) -> Result<(), String> {
        let bad = |m: String| Err(format!("port {port}: route: {m}"));
        match self.via.as_str() {
            "direct" => {
                if self.repeater.is_some() {
                    return bad("repeater is only used with via = \"repeater\"".into());
                }
                if self.scope == "reflector" {
                    return bad("scope = \"reflector\" needs via = \"repeater\"".into());
                }
            }
            "repeater" => {
                let Some(r) = &self.repeater else {
                    return bad(
                        "via = \"repeater\" needs repeater = \"CALL M\" (call sign and module)"
                            .into(),
                    );
                };
                if let Err(e) = crate::route::parse_repeater(r) {
                    return bad(e);
                }
                if self.scope != "repeater" && self.scope != "reflector" {
                    return bad("scope must be repeater or reflector".into());
                }
            }
            v => return bad(format!("via must be direct or repeater, not '{v}'")),
        }
        if self.recheck_min == 0 || self.recheck_min > 24 * 60 {
            return bad("recheck_min must be 1-1440".into());
        }
        if self.duty_percent.is_some_and(|d| d == 0 || d > 100) {
            return bad("duty_percent must be 1-100".into());
        }
        if self
            .max_over_ms
            .is_some_and(|m| !(2_000..=60_000).contains(&m))
        {
            return bad("max_over_ms must be 2000-60000".into());
        }
        if self
            .duty_window_s
            .is_some_and(|w| !(60..=3_600).contains(&w))
        {
            return bad("duty_window_s must be 60-3600".into());
        }
        for (k, v) in [
            ("holdoff_ms", self.holdoff_ms),
            ("jitter_ms", self.jitter_ms),
            ("voice_gap_ms", self.voice_gap_ms),
            ("min_gap_ms", self.min_gap_ms),
            ("piece_gap_ms", self.piece_gap_ms),
        ] {
            if v.is_some_and(|v| v > 120_000) {
                return bad(format!("{k} must be at most 120000"));
            }
        }
        Ok(())
    }
}

fn default_civ_baud() -> u32 {
    19200
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PositionConfig {
    pub lat: f64,
    pub lon: f64,
    pub alt_m: Option<f64>,
    #[serde(default = "default_pos_comment")]
    pub comment: String,
    /// APRS symbol, table + code (`/-` house, `/>` car, `/a` ambulance).
    #[serde(default = "default_symbol")]
    pub symbol: String,
}

/// Where this station's live position comes from: a serial NMEA receiver,
/// or a phone app such as GPS2IP over the network. Exactly one of
/// `serial`, `tcp`, `listen`, `udp` and `websocket`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GpsConfig {
    pub serial: Option<String>,
    #[serde(default = "default_gps_baud")]
    pub baud: u32,
    /// `host:port` to connect to (the phone listens).
    pub tcp: Option<String>,
    /// Port, or `address:port`, where the phone connects over TCP.
    pub listen: Option<Listen>,
    /// Port, or `address:port`, where the phone sends UDP datagrams.
    pub udp: Option<Listen>,
    /// With `udp`: an IPv4 multicast group to join.
    pub group: Option<String>,
    /// Port, or `address:port`, where the phone connects by WebSocket.
    pub websocket: Option<Listen>,
    /// Send our position automatically every this many minutes, when it
    /// has moved at least `BEACON_MOVE_M` since the last one sent.
    pub beacon_min: Option<u64>,
    /// Port for automatic beacons; default the only port.
    pub port: Option<String>,
    #[serde(default = "default_gps_symbol")]
    pub symbol: String,
    pub comment: Option<String>,
}

/// A port number (`11123`), or a string: `"11123"` or `"address:port"`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Listen {
    Port(u16),
    Text(String),
}

impl Listen {
    /// The address to bind; a bare port listens on every IPv4 address.
    pub fn addr(&self) -> Option<SocketAddr> {
        let a = match self {
            Listen::Port(p) => SocketAddr::from(([0, 0, 0, 0], *p)),
            Listen::Text(t) => match t.trim().parse::<u16>() {
                Ok(p) => SocketAddr::from(([0, 0, 0, 0], p)),
                Err(_) => t.trim().parse().ok()?,
            },
        };
        (a.port() > 0).then_some(a)
    }
}

/// `[gps]` resolved: where to read from.
#[derive(Debug, Clone, PartialEq)]
pub enum GpsSource {
    Serial {
        path: String,
        baud: u32,
    },
    /// Connect to `host:port`.
    Connect(String),
    /// Accept TCP connections.
    Listen(SocketAddr),
    /// Receive datagrams; join `group` if set.
    Udp {
        bind: SocketAddr,
        group: Option<Ipv4Addr>,
    },
    /// Accept WebSocket connections.
    WebSocket(SocketAddr),
}

impl PositionConfig {
    /// Why the section is wrong, if it is.
    pub fn check(&self) -> Result<(), String> {
        if !(-90.0..=90.0).contains(&self.lat) || !(-180.0..=180.0).contains(&self.lon) {
            return Err("lat/lon out of range".into());
        }
        if self.symbol.chars().count() != 2 {
            return Err("symbol must be 2 characters (table + code)".into());
        }
        Ok(())
    }
}

impl GpsConfig {
    /// Why the section is wrong, if it is; `ports` are the port names.
    pub fn check(&self, ports: &[&str]) -> Result<(), String> {
        self.mode()?;
        if self.symbol.chars().count() != 2 {
            return Err("symbol must be 2 characters (table + code)".into());
        }
        if let Some(m) = self.beacon_min {
            if !(1..=1440).contains(&m) {
                return Err("beacon_min must be 1 to 1440".into());
            }
            match &self.port {
                Some(p) if !ports.contains(&p.as_str()) => {
                    return Err(format!("port '{p}' is not a configured port"));
                }
                None if ports.len() != 1 => {
                    return Err("beacon_min needs port = the port to send on".into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Where to read from, or why the section is wrong.
    pub fn mode(&self) -> Result<GpsSource, String> {
        let set = [
            self.serial.is_some(),
            self.tcp.is_some(),
            self.listen.is_some(),
            self.udp.is_some(),
            self.websocket.is_some(),
        ];
        if set.iter().filter(|x| **x).count() != 1 {
            return Err("set exactly one of serial, tcp, listen, udp and websocket".into());
        }
        if self.group.is_some() && self.udp.is_none() {
            return Err("group goes with udp".into());
        }
        let port = |l: &Listen, key: &str| {
            l.addr()
                .ok_or_else(|| format!("{key} must be a port, e.g. 11123, or \"address:port\""))
        };
        if let Some(path) = &self.serial {
            return Ok(GpsSource::Serial {
                path: path.clone(),
                baud: self.baud,
            });
        }
        if let Some(t) = &self.tcp {
            let ok = t
                .rsplit_once(':')
                .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0));
            if !ok {
                return Err("tcp must be host:port, e.g. \"172.20.10.1:11123\"".into());
            }
            return Ok(GpsSource::Connect(t.clone()));
        }
        if let Some(l) = &self.listen {
            return Ok(GpsSource::Listen(port(l, "listen")?));
        }
        if let Some(w) = &self.websocket {
            return Ok(GpsSource::WebSocket(port(w, "websocket")?));
        }
        let bind = port(self.udp.as_ref().expect("one is set"), "udp")?;
        let group = match &self.group {
            None => None,
            Some(g) => match g.trim().parse::<Ipv4Addr>() {
                Ok(ip) if ip.is_multicast() => Some(ip),
                _ => {
                    return Err(format!(
                    "group '{g}' is not an IPv4 multicast address (224.0.0.0 to 239.255.255.255)"
                ))
                }
            },
        };
        Ok(GpsSource::Udp { bind, group })
    }

    /// The source in words, for logs and the app.
    pub fn source(&self) -> String {
        match self.mode() {
            Ok(GpsSource::Serial { path, baud }) => format!("{path} @ {baud}"),
            Ok(GpsSource::Connect(t)) => format!("tcp {t}"),
            Ok(GpsSource::Listen(a)) => format!("tcp port {}", a.port()),
            Ok(GpsSource::Udp { bind, group: None }) => format!("udp port {}", bind.port()),
            Ok(GpsSource::Udp {
                bind,
                group: Some(g),
            }) => format!("udp port {}, group {g}", bind.port()),
            Ok(GpsSource::WebSocket(a)) => format!("websocket port {}", a.port()),
            Err(_) => "none".into(),
        }
    }
}

fn default_gps_baud() -> u32 {
    4800
}

fn default_gps_symbol() -> String {
    "/>".into()
}

fn default_pos_comment() -> String {
    "Aether DV".into()
}

fn default_symbol() -> String {
    "/-".into()
}

fn default_max_incoming() -> u32 {
    4096
}

fn default_api() -> String {
    "127.0.0.1:7373".into()
}

// Parsed once at start-up; the size difference doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum PortConfig {
    Ratflector {
        name: String,
        host: String,
        #[serde(default = "default_rfl_port")]
        tcp_port: u16,
        password: Option<String>,
        /// Kept in the profile but not connected (**Disable** in the app).
        #[serde(default)]
        disabled: bool,
    },
    Serial {
        name: String,
        path: String,
        #[serde(default = "default_baud")]
        baud: u32,
        profile: String,
        #[serde(default = "default_mode")]
        mode: String,
        /// `xonxoff` (default): the engine honours the radio's XOFF/XON
        /// (0x13/0x11), pausing writes and removing them from received
        /// data. Icom radios send them when a larger block fills their
        /// buffer (bench Test 5, 2026-11). `none`: ignore them. `software`:
        /// the OS driver's XON/XOFF (legacy; D-RATS lost bytes with it,
        /// DR#253/#262).
        #[serde(default = "default_flow")]
        flow: String,
        /// Most bytes written for one over. DV slow data: default 180, what
        /// the IC-9700 and ID-52 PLUS always sent whole on the bench; too
        /// large loses data on these radios. Fast Data: no limit unless
        /// set (no radio's Fast Data limit is measured yet).
        #[serde(default)]
        piece_bytes: Option<usize>,
        /// `ecc` (default): frames go on the air as error-correcting
        /// packets (ADR 0010), which survive a marginal path but only Aether
        /// DV decodes. `drats`: D-RATS envelopes, readable by any D-RATS
        /// station. Both are received either way.
        #[serde(default = "default_link")]
        link: String,
        /// Chat lines to one station on error-corrected frames ask for a
        /// receipt (ADR-0011). Most transmissions of a line without one:
        /// 1 (default) to 3. 0 asks for no receipts.
        #[serde(default = "default_chat_sends")]
        chat_sends: u32,
        /// Raise DTR when the port opens. Default: on for Kenwood
        /// profiles, off otherwise. Linux and macOS raise it anyway.
        #[serde(default)]
        dtr: Option<bool>,
        /// Raise RTS when the port opens (default off). Linux and macOS
        /// raise it anyway. On Windows the IC-9700 took data from Aether DV
        /// only after long waits with both lines low, and at once from
        /// PuTTY, which raises both (2026-12-08).
        #[serde(default)]
        rts: Option<bool>,
        /// Optional CI-V control channel to the same radio (`[port.civ]`).
        civ: Option<CivConfig>,
        /// How this radio reaches other stations (`[port.route]`).
        #[serde(default)]
        route: Option<RouteConfig>,
    },
    /// Text in MT63 through fldigi or an RPMI modem (design note 14 §4).
    Text {
        name: String,
        /// fldigi (default) or rpmi.
        #[serde(default = "default_fldigi")]
        modem: String,
        /// fldigi's XML-RPC address, or the RPMI adapter's.
        address: Option<String>,
        /// fldigi's mode name: MT63-2KL (default), MT63-1KS…
        #[serde(default = "default_mt63")]
        mode: String,
    },
    /// An HF or FM data modem through RPMI (design note 14 §3).
    Rpmi {
        name: String,
        /// aether, vara-hf, vara-fm, mercury, data2g or adapter.
        modem: String,
        /// The modem's command port (or, for `adapter`, the RPMI adapter).
        address: Option<String>,
        /// Hz, where the modem offers a choice (VARA HF: 500, 2300, 2750).
        bandwidth: Option<i64>,
        /// Hang up after this many seconds with nothing to send or receive.
        #[serde(default = "default_idle_s")]
        idle_s: u64,
        /// Answer calls to this station.
        #[serde(default = "default_true")]
        listen: bool,
    },
    /// An FM radio through a sound modem or TNC (design note 14 §2).
    Packet {
        name: String,
        /// `kiss` (default) or `agwpe`.
        #[serde(default = "default_kiss")]
        protocol: String,
        /// The modem's address for KISS or AGWPE over TCP.
        host: Option<String>,
        /// Default 8001 (Direwolf's KISS), 8000 for AGWPE.
        tcp_port: Option<u16>,
        /// KISS over a serial port instead of TCP (a radio's TNC).
        serial: Option<String>,
        #[serde(default = "default_baud")]
        baud: u32,
        /// AGWPE: the modem's radio port, 0 for the first.
        #[serde(default)]
        agw_port: u8,
        /// `afsk1200` (default) or `g3ruh9600`: timing only.
        #[serde(default = "default_afsk")]
        modem: String,
        #[serde(default)]
        digipeaters: Vec<String>,
        /// KISS TXDELAY sent at connect; unset leaves the TNC's own.
        txdelay_ms: Option<u32>,
        #[serde(default = "default_link")]
        link: String,
        #[serde(default = "default_chat_sends")]
        chat_sends: u32,
        /// Through an FM repeater: the repeater courtesy preset.
        #[serde(default)]
        repeater: bool,
    },
}

fn default_fldigi() -> String {
    "fldigi".into()
}
fn default_mt63() -> String {
    "MT63-2KL".into()
}
fn default_idle_s() -> u64 {
    60
}
fn default_kiss() -> String {
    "kiss".into()
}
fn default_afsk() -> String {
    "afsk1200".into()
}

fn default_rfl_port() -> u16 {
    9000
}
fn default_baud() -> u32 {
    9600
}
fn default_mode() -> String {
    "slow".into()
}
fn default_receipt_wait() -> u64 {
    45
}
fn default_chat_sends() -> u32 {
    1
}
fn default_link() -> String {
    "ecc".into()
}
fn default_flow() -> String {
    "xonxoff".into()
}

impl PortConfig {
    /// A packet port's settings, against the station's call sign.
    fn check_packet(&self, callsign: &str) -> Result<(), String> {
        let PortConfig::Packet {
            name,
            protocol,
            host,
            serial,
            modem,
            digipeaters,
            link,
            chat_sends,
            ..
        } = self
        else {
            return Ok(());
        };
        let bad = |m: String| Err(format!("port {name}: {m}"));
        match (protocol.as_str(), host, serial) {
            ("kiss", Some(_), None) | ("kiss", None, Some(_)) | ("agwpe", Some(_), None) => {}
            ("kiss", ..) => return bad("a KISS port needs host (TCP) or serial, not both".into()),
            ("agwpe", ..) => return bad("an AGWPE port needs host, and no serial".into()),
            _ => return bad("protocol must be kiss or agwpe".into()),
        }
        if !["afsk1200", "g3ruh9600"].contains(&modem.as_str()) {
            return bad("modem must be afsk1200 or g3ruh9600".into());
        }
        if crate::ports::LinkMode::parse(link).is_none() {
            return bad("link must be ecc or drats".into());
        }
        if *chat_sends > crate::engine::MAX_CHAT_SENDS {
            return bad("chat_sends must be 0 to 3".into());
        }
        if digipeaters.len() > 8 {
            return bad("at most 8 digipeaters".into());
        }
        for c in std::iter::once(callsign).chain(digipeaters.iter().map(String::as_str)) {
            if crate::ports::packet::ax25_addr(c, false, false).is_none() {
                return bad(format!(
                    "AX.25 cannot carry {c}: at most 6 letters and digits, and an SSID of 0 to 15"
                ));
            }
        }
        Ok(())
    }

    pub fn name(&self) -> &str {
        match self {
            PortConfig::Ratflector { name, .. }
            | PortConfig::Serial { name, .. }
            | PortConfig::Packet { name, .. }
            | PortConfig::Rpmi { name, .. }
            | PortConfig::Text { name, .. } => name,
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Parse(String),
    Invalid(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Parse(e) => write!(f, "config parse error: {e}"),
            ConfigError::Invalid(e) => write!(f, "invalid config: {e}"),
        }
    }
}
impl std::error::Error for ConfigError {}

impl Config {
    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        let mut c: Config = toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))?;
        c.callsign = c.callsign.trim().to_ascii_uppercase();
        if c.callsign.len() < 3 || c.callsign.len() > 8 {
            return Err(ConfigError::Invalid(
                "callsign must be 3-8 characters (DDT2 station field)".into(),
            ));
        }
        let mut names: Vec<&str> = c.ports.iter().map(PortConfig::name).collect();
        names.sort();
        names.dedup();
        if names.len() != c.ports.len() {
            return Err(ConfigError::Invalid("port names must be unique".into()));
        }
        if let Some(p) = &c.position {
            p.check()
                .map_err(|m| ConfigError::Invalid(format!("position: {m}")))?;
        }
        if let Some(g) = &c.gps {
            let names: Vec<&str> = c.ports.iter().map(PortConfig::name).collect();
            g.check(&names)
                .map_err(|m| ConfigError::Invalid(format!("gps: {m}")))?;
        }
        if !(5..=600).contains(&c.receipt_wait_s) {
            return Err(ConfigError::Invalid(
                "receipt_wait_s must be 5 to 600".into(),
            ));
        }
        for p in &c.ports {
            if let PortConfig::Packet { .. } = p {
                p.check_packet(&c.callsign).map_err(ConfigError::Invalid)?;
            }
            if let PortConfig::Text {
                name,
                modem,
                address,
                mode,
            } = p
            {
                crate::ports::text::TextModem::from_config(modem, address.as_deref(), mode)
                    .map_err(|e| ConfigError::Invalid(format!("port {name}: {e}")))?;
            }
            if let PortConfig::Rpmi {
                name,
                modem,
                address,
                idle_s,
                ..
            } = p
            {
                crate::ports::rpmi::Modem::from_config(modem, address.as_deref())
                    .map_err(|e| ConfigError::Invalid(format!("port {name}: {e}")))?;
                if !(10..=3600).contains(idle_s) {
                    return Err(ConfigError::Invalid(format!(
                        "port {name}: idle_s must be 10 to 3600"
                    )));
                }
            }
            if let PortConfig::Serial {
                civ: Some(civ),
                profile,
                ..
            } = p
            {
                if aether_civ::model(profile).is_none() {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: CI-V is configured but profile '{profile}' has no documented Fast Data command (known: {})",
                        p.name(),
                        aether_civ::MODELS.iter().map(|m| m.id).collect::<Vec<_>>().join(", ")
                    )));
                }
                if civ.addr.is_some() && civ.addr_byte().is_none() {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: civ.addr must be a hex byte such as \"A2\"",
                        p.name()
                    )));
                }
            }
            if let PortConfig::Serial {
                route: Some(route), ..
            } = p
            {
                route.validate(p.name()).map_err(ConfigError::Invalid)?;
            }
            if let PortConfig::Serial {
                piece_bytes: Some(n),
                ..
            } = p
            {
                if !(64..=2048).contains(n) {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: piece_bytes must be 64 to 2048",
                        p.name()
                    )));
                }
            }
            if let PortConfig::Serial { link, .. } = p {
                if crate::ports::LinkMode::parse(link).is_none() {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: link must be ecc or drats",
                        p.name()
                    )));
                }
            }
            if let PortConfig::Serial { chat_sends, .. } = p {
                if *chat_sends > crate::engine::MAX_CHAT_SENDS {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: chat_sends must be 0 to 3",
                        p.name()
                    )));
                }
            }
            if let PortConfig::Serial { mode, flow, .. } = p {
                if mode != "slow" && mode != "fast" {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: mode must be slow or fast",
                        p.name()
                    )));
                }
                if !["xonxoff", "none", "software"].contains(&flow.as_str()) {
                    return Err(ConfigError::Invalid(format!(
                        "port {}: flow must be xonxoff, none or software",
                        p.name()
                    )));
                }
            }
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_examples_parse_with_and_without_position() {
        for (name, text) in [
            ("ic9700", include_str!("../../../examples/ic9700.toml")),
            ("id52plus", include_str!("../../../examples/id52plus.toml")),
            ("tmd750", include_str!("../../../examples/tmd750.toml")),
        ] {
            let c = Config::parse(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(c.capture, "{name}");
            let with_pos = text
                .replace("# [position]", "[position]")
                .replace("# lat = ", "lat = ")
                .replace("# lon = ", "lon = ")
                .replace("# comment = ", "comment = ")
                .replace("# symbol = ", "symbol = ");
            let c =
                Config::parse(&with_pos).unwrap_or_else(|e| panic!("{name} with position: {e}"));
            assert_eq!(c.position.unwrap().symbol, "/-");
            if text.contains("# [gps]") {
                let with_gps = text
                    .replace("# [gps]", "[gps]")
                    .replace("# serial = ", "serial = ")
                    .replace("# beacon_min = ", "beacon_min = ");
                let c = Config::parse(&with_gps).unwrap_or_else(|e| panic!("{name} with gps: {e}"));
                assert_eq!(c.gps.unwrap().beacon_min, Some(10));
            }
            let with_route = text
                .replace("# [port.route]", "[port.route]")
                .replace("# via = ", "via = ")
                .replace("# repeater = ", "repeater = ")
                .replace("# scope = ", "scope = ");
            let c = Config::parse(&with_route).unwrap_or_else(|e| panic!("{name} with route: {e}"));
            assert!(
                c.ports.iter().any(|p| matches!(p, PortConfig::Serial { route: Some(r), .. } if r.via == "repeater")),
                "{name}: route attaches to the radio port"
            );
        }
        let bad = "callsign = \"KK4ODA\"\n[position]\nlat = 95.0\nlon = 0.0\n";
        assert!(Config::parse(bad).is_err());
    }

    #[test]
    fn gps_section() {
        let port = "[[port]]\nkind = \"serial\"\nname = \"r\"\npath = \"/dev/x\"\nprofile = \"icom-id52plus\"\n";
        let cfg =
            |gps: &str| Config::parse(&format!("callsign = \"KK4ODA\"\n[gps]\n{gps}\n{port}"));
        let g = cfg("serial = \"COM9\"").unwrap().gps.unwrap();
        assert_eq!(
            (g.baud, g.symbol.as_str(), g.source()),
            (4800, "/>", "COM9 @ 4800".to_string())
        );
        let g = cfg("tcp = \"192.168.1.20:11123\"\nbeacon_min = 10")
            .unwrap()
            .gps
            .unwrap();
        assert_eq!(g.beacon_min, Some(10));
        let src = |gps: &str| cfg(gps).unwrap().gps.unwrap().source();
        assert_eq!(src("listen = 11123"), "tcp port 11123");
        assert_eq!(src("udp = \"11123\""), "udp port 11123");
        assert_eq!(
            src("udp = \"0.0.0.0:11123\"\ngroup = \"239.255.1.1\""),
            "udp port 11123, group 239.255.1.1"
        );
        assert_eq!(src("websocket = 11124"), "websocket port 11124");
        assert_eq!(
            cfg("listen = \"172.20.10.2:5000\"")
                .unwrap()
                .gps
                .unwrap()
                .mode(),
            Ok(GpsSource::Listen("172.20.10.2:5000".parse().unwrap()))
        );
        for bad in [
            "",
            "serial = \"COM9\"\ntcp = \"h:1\"",
            "listen = 11123\nudp = 11123",
            "listen = 0",
            "listen = \"phone\"",
            "udp = 11123\ngroup = \"10.0.0.1\"",
            "listen = 11123\ngroup = \"239.255.1.1\"",
            "tcp = \"192.168.1.20\"",
            "tcp = \"h:0\"",
            "serial = \"COM9\"\nbeacon_min = 0",
            "serial = \"COM9\"\nbeacon_min = 5\nport = \"nope\"",
            "serial = \"COM9\"\nsymbol = \"x\"",
            "serial = \"COM9\"\nspeed = 1",
        ] {
            assert!(cfg(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_example() {
        let c = Config::parse(
            r#"
            callsign = "kk4oda"
            [[port]]
            kind = "ratflector"
            name = "sewx"
            host = "sewx.ratflector.com"
            [[port]]
            kind = "serial"
            name = "IC-9700"
            path = "/dev/ttyUSB0"
            profile = "icom-ic9700"
            "#,
        )
        .unwrap();
        assert_eq!(c.callsign, "KK4ODA");
        assert_eq!(c.api_listen, "127.0.0.1:7373");
        assert_eq!(c.ports.len(), 2);
        assert!(matches!(
            &c.ports[0],
            PortConfig::Ratflector { tcp_port: 9000, .. }
        ));
        assert!(
            matches!(&c.ports[1], PortConfig::Serial { baud: 9600, mode, .. } if mode == "slow")
        );
    }

    #[test]
    fn serial_lines_default_to_the_profile_and_can_be_raised() {
        let port = |extra: &str| {
            let c = Config::parse(&format!(
                "callsign = \"KK4ODA\"\n[[port]]\nkind = \"serial\"\nname = \"IC-9700\"\npath = \"COM5\"\nprofile = \"icom-ic9700\"\n{extra}"
            ))
            .unwrap();
            match &c.ports[0] {
                PortConfig::Serial { dtr, rts, .. } => (*dtr, *rts),
                _ => unreachable!(),
            }
        };
        assert_eq!(port(""), (None, None));
        assert_eq!(port("dtr = true\nrts = true\n"), (Some(true), Some(true)));
    }

    #[test]
    fn chat_sends_is_0_to_3_and_defaults_to_1() {
        let base = "callsign = \"KK4ODA\"\n[[port]]\nkind = \"serial\"\nname = \"r\"\npath = \"/dev/x\"\nprofile = \"icom-id51plus\"\n";
        let sends = |extra: &str| match Config::parse(&format!("{base}{extra}")) {
            Ok(c) => match &c.ports[0] {
                PortConfig::Serial { chat_sends, .. } => Some(*chat_sends),
                _ => None,
            },
            Err(_) => None,
        };
        assert_eq!(sends(""), Some(1));
        assert_eq!(sends("chat_sends = 0\n"), Some(0));
        assert_eq!(sends("chat_sends = 3\n"), Some(3));
        assert_eq!(sends("chat_sends = 4\n"), None);
    }

    #[test]
    fn route_tables() {
        let base = "callsign = \"KK4ODA\"\n[[port]]\nkind = \"serial\"\nname = \"r\"\npath = \"/dev/x\"\nprofile = \"icom-id51plus\"\n";
        let ok = format!("{base}[port.route]\nvia = \"repeater\"\nrepeater = \"W4DOC B\"\n");
        let c = Config::parse(&ok).unwrap();
        let PortConfig::Serial { route: Some(p), .. } = &c.ports[0] else {
            panic!("route");
        };
        assert_eq!(
            (p.scope.as_str(), p.recheck_min, p.infer_voice),
            ("repeater", 30, true)
        );
        for bad in [
            "[port.route]\nvia = \"repeater\"\n",
            "[port.route]\nvia = \"repeater\"\nrepeater = \"W4DOC\"\n",
            "[port.route]\nvia = \"repeater\"\nrepeater = \"W4DOC B\"\nscope = \"world\"\n",
            "[port.route]\nscope = \"reflector\"\n",
            "[port.route]\nvia = \"satellite\"\n",
            "[port.route]\nvia = \"repeater\"\nrepeater = \"W4DOC B\"\nduty_percent = 0\n",
        ] {
            assert!(Config::parse(&format!("{base}{bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_bad_configs() {
        assert!(Config::parse("callsign = \"TOOLONGCALL\"").is_err());
        assert!(Config::parse("callsign = \"KK4ODA\"\nbogus = 1").is_err());
        let dup = "callsign=\"KK4ODA\"\n[[port]]\nkind=\"ratflector\"\nname=\"a\"\nhost=\"h\"\n[[port]]\nkind=\"ratflector\"\nname=\"a\"\nhost=\"h\"";
        assert!(Config::parse(dup).is_err());
    }
}
