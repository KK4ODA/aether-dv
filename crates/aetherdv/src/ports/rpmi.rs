//! RPMI port (design note 14 §3): an HF or FM data modem driven through
//! RadioPost's Modem Interface (RP-4). The modem's link is a reliable byte
//! stream to one station at a time, so this port calls the station its
//! frames are for, sends them on the link, and hangs up when the link has
//! been idle. Chat to everyone goes as an RPMI broadcast where the modem
//! carries one, and is refused where it does not.
//!
//! For VARA HF, VARA FM, Mercury, Data2G and Aether HF's VARA-compatible
//! port the engine runs RadioPost's bridge in-process (`radiopost-mercury`)
//! on a loopback port of its own; `adapter` connects to any RPMI adapter
//! already running.

use std::collections::{HashMap, VecDeque};

use ::rpmi::host::{Event as RpmiEvent, Host};
use ::rpmi::wire::{line_of, parse_line};
use ::rpmi::Message;
use tokio::io::{AsyncBufReadExt, BufReader};

use super::*;

/// Which modem the port drives, and how it is reached.
#[derive(Debug, Clone, PartialEq)]
pub enum Modem {
    /// RadioPost's VARA-style bridge, in-process, to this command port.
    Bridge {
        dialect: radiopost_mercury::bridge::Dialect,
        address: String,
    },
    /// An RPMI adapter already listening at this address.
    Adapter { address: String },
}

impl Modem {
    /// From the profile's `modem` and `address` (default addresses as RP-4
    /// and the modems' own defaults give them).
    pub fn from_config(modem: &str, address: Option<&str>) -> Result<Modem, String> {
        use radiopost_mercury::bridge::Dialect;
        let addr = |d: &str| address.unwrap_or(d).to_string();
        Ok(match modem {
            "vara-hf" | "aether" => Modem::Bridge {
                dialect: Dialect::VaraHf,
                address: addr("127.0.0.1:8300"),
            },
            "vara-fm" => Modem::Bridge {
                dialect: Dialect::VaraFm,
                address: addr("127.0.0.1:8300"),
            },
            "mercury" => Modem::Bridge {
                dialect: Dialect::Mercury,
                address: addr("127.0.0.1:8300"),
            },
            "data2g" => Modem::Bridge {
                dialect: Dialect::Data2G,
                address: addr("127.0.0.1:8300"),
            },
            "adapter" => Modem::Adapter {
                address: addr(&format!("127.0.0.1:{}", ::rpmi::DEFAULT_PORT)),
            },
            other => {
                return Err(format!(
                "modem must be aether, vara-hf, vara-fm, mercury, data2g or adapter, not {other}"
            ))
            }
        })
    }

    pub fn describe(&self) -> String {
        match self {
            Modem::Bridge { dialect, address } => format!("{} at {address}", dialect.name()),
            Modem::Adapter { address } => format!("RPMI adapter at {address}"),
        }
    }
}

pub struct RpmiParams {
    pub tap: Tap,
    pub name: String,
    pub callsign: String,
    pub modem: Modem,
    pub bandwidth: Option<i64>,
    /// Hang up after this long with nothing sent or received.
    pub idle_ms: u64,
    pub listen: bool,
    pub app: String,
}

/// A frame waiting for its station's link.
struct Queued {
    to: String,
    bytes: Vec<u8>,
    token: Option<i64>,
}

/// The link up now.
struct Up {
    link: String,
    remote: String,
    last: u64,
}

/// How long a link to one station stays up for frames to another before
/// it is closed and the next call starts.
const SWITCH_IDLE_MS: u64 = 2_000;
/// Longest wait for the adapter's answer to `hello`, `callsigns`, `listen`.
const OPEN_WAIT: Duration = Duration::from_secs(15);

/// The station a D-RATS frame on the wire is for, upper case.
fn frame_dst(bytes: &[u8]) -> Option<String> {
    let mut d = Deframer::default();
    let mut ev = Vec::new();
    d.feed(bytes, &mut ev);
    ev.into_iter().find_map(|e| match e {
        Event::Frame { frame, .. } => Some(
            String::from_utf8_lossy(&frame.dst)
                .trim()
                .to_ascii_uppercase(),
        ),
        _ => None,
    })
}

/// Start the in-process bridge (once per port; it serves each host the
/// port connects as) and return where it listens.
fn start_bridge(m: &Modem, tap: &Tap) -> Result<String, String> {
    match m {
        Modem::Adapter { address } => Ok(address.clone()),
        Modem::Bridge { dialect, address } => {
            let tap = tap.clone();
            let note: radiopost_mercury::serve::Note =
                std::sync::Arc::new(move |line: &str| tap.note(&format!("modem: {line}")));
            radiopost_mercury::serve::listen_speaking("127.0.0.1:0", address, *dialect, note)
                .map(|a| a.to_string())
                .map_err(|e| format!("the bridge could not start: {e}"))
        }
    }
}

/// One host connection to the adapter: lines out, events in.
pub(super) struct Conn {
    write: OwnedWriteHalf,
    lines: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    pub(super) host: Host,
}

impl Conn {
    pub(super) async fn send(&mut self, m: &Message) -> std::io::Result<()> {
        let mut line = line_of(m);
        line.push('\n');
        self.write.write_all(line.as_bytes()).await
    }

    /// The next event, or `Err` once the adapter has gone.
    pub(super) async fn next(&mut self) -> Result<RpmiEvent, String> {
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .map_err(|e| e.to_string())?
                .ok_or("the adapter closed the connection")?;
            if line.trim().is_empty() {
                continue;
            }
            match parse_line(&line).map_err(|_| "a line that is not RPMI".to_string()) {
                Ok(m) => return RpmiEvent::read(&m),
                Err(e) => return Err(e),
            }
        }
    }

    /// Send a request and wait for its answer, keeping other events.
    async fn ask(&mut self, m: Message, kept: &mut Vec<RpmiEvent>) -> Result<RpmiEvent, String> {
        let id = m.get("id").cloned();
        self.send(&m).await.map_err(|e| e.to_string())?;
        tokio::time::timeout(OPEN_WAIT, async {
            loop {
                let ev = self.next().await?;
                let answers = match &ev {
                    RpmiEvent::Hello { id: i, .. } | RpmiEvent::Error { id: i, .. } => *i == id,
                    RpmiEvent::Ok { id: i } => Some(i) == id.as_ref(),
                    _ => false,
                };
                if answers {
                    return Ok(ev);
                }
                kept.push(ev);
            }
        })
        .await
        .map_err(|_| "the adapter did not answer".to_string())?
    }
}

fn refused(ev: &RpmiEvent) -> Option<String> {
    match ev {
        RpmiEvent::Error { code, text, .. } => Some(match text {
            Some(t) => format!("{code}: {t}"),
            None => code.clone(),
        }),
        _ => None,
    }
}

/// Connect, say hello, give the call sign and turn answering on. Returns
/// the connection and whether the modem carries broadcasts.
pub(super) async fn open(
    addr: &str,
    p: &RpmiParams,
    kept: &mut Vec<RpmiEvent>,
) -> Result<(Conn, bool, String), String> {
    let s = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let _ = s.set_nodelay(true);
    let (r, w) = s.into_split();
    let mut c = Conn {
        write: w,
        lines: BufReader::new(r).lines(),
        host: Host::new(),
    };
    let hello = c.host.hello(&p.app);
    let (broadcast, modem) = match c.ask(hello, kept).await? {
        RpmiEvent::Hello { caps, modem, .. } => (caps.broadcast, modem),
        other => return Err(refused(&other).unwrap_or_else(|| "no hello".into())),
    };
    let calls = c.host.callsigns(&[p.callsign.as_str()]);
    if let Some(e) = refused(&c.ask(calls, kept).await?) {
        return Err(format!("the call sign was refused ({e})"));
    }
    let listen = c.host.listen(p.listen);
    if let Some(e) = refused(&c.ask(listen, kept).await?) {
        return Err(format!("answering could not be set ({e})"));
    }
    Ok((c, broadcast, modem))
}

pub async fn run_rpmi(p: RpmiParams, mut cmd: mpsc::Receiver<PortCmd>, evt: mpsc::Sender<PortEvt>) {
    let epoch = Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    let mut queue: VecDeque<Queued> = VecDeque::new();
    let mut bridge: Option<String> = None;
    let state = |s: &'static str, d: String| PortEvt::State {
        port: p.name.clone(),
        state: s,
        detail: Some(d),
    };
    loop {
        if bridge.is_none() {
            match start_bridge(&p.modem, &p.tap) {
                Ok(a) => bridge = Some(a),
                Err(e) => {
                    let _ = evt.send(state("absent", e)).await;
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            }
        }
        let addr = bridge.clone().expect("set above");
        let _ = evt.send(state("connecting", p.modem.describe())).await;
        let mut kept = Vec::new();
        let (mut c, can_broadcast, modem) = match open(&addr, &p, &mut kept).await {
            Ok(x) => x,
            Err(e) => {
                p.tap.note(&format!("not up: {e}"));
                let mut out = vec![state("backoff", format!("{}: {e}", p.modem.describe()))];
                // Nothing can go now: fail what waits, honestly.
                while let Ok(c) = cmd.try_recv() {
                    if let PortCmd::Send { token: Some(t), .. } = c {
                        out.push(PortEvt::NotTransmitted {
                            port: p.name.clone(),
                            token: t,
                            reason: "the modem is not reachable".into(),
                        });
                    }
                }
                for q in queue.drain(..) {
                    if let Some(t) = q.token {
                        out.push(PortEvt::NotTransmitted {
                            port: p.name.clone(),
                            token: t,
                            reason: "the modem is not reachable".into(),
                        });
                    }
                }
                if !emit(&evt, out).await {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        let _ = evt
            .send(state(
                "up",
                format!(
                    "{modem}{}",
                    if can_broadcast {
                        ""
                    } else {
                        ", one station at a time"
                    }
                ),
            ))
            .await;
        p.tap
            .note(&format!("up: {modem}, broadcasts {can_broadcast}"));
        let mut up: Option<Up> = None;
        // A call under way: its `connect` id and the station called.
        let mut calling: Option<(serde_json::Value, String)> = None;
        let mut closing = false;
        let mut decoders: HashMap<String, Deframer> = HashMap::new();
        let mut events: VecDeque<RpmiEvent> = kept.into();
        let lost: String = 'conn: loop {
            // Events read while waiting for answers come first.
            while let Some(ev) = events.pop_front() {
                let mut out = Vec::new();
                match ev {
                    RpmiEvent::Connected {
                        id, link, remote, ..
                    } => {
                        if calling
                            .as_ref()
                            .is_some_and(|(cid, _)| Some(cid) == id.as_ref())
                        {
                            calling = None;
                        }
                        p.tap.note(&format!("link {link} up with {remote}"));
                        up = Some(Up {
                            link,
                            remote: remote.to_ascii_uppercase(),
                            last: now(),
                        });
                        closing = false;
                    }
                    RpmiEvent::Failed { id, code, text, .. } => {
                        let Some((cid, who)) = calling.take() else {
                            continue;
                        };
                        if id.as_ref() != Some(&cid) {
                            calling = Some((cid, who));
                            continue;
                        }
                        let why = format!(
                            "the call to {who} failed ({code}{})",
                            text.map(|t| format!(": {t}")).unwrap_or_default()
                        );
                        p.tap.note(&why);
                        queue.retain(|q| {
                            if q.to != who {
                                return true;
                            }
                            if let Some(t) = q.token {
                                out.push(PortEvt::NotTransmitted {
                                    port: p.name.clone(),
                                    token: t,
                                    reason: why.clone(),
                                });
                            }
                            false
                        });
                    }
                    RpmiEvent::Received { link, data } => {
                        let remote = up
                            .as_ref()
                            .filter(|u| u.link == link)
                            .map(|u| u.remote.clone())
                            .unwrap_or_else(|| link.clone());
                        if let Some(u) = up.as_mut() {
                            u.last = now();
                        }
                        p.tap.rx(&data);
                        deliver(
                            &p.name,
                            decoders.entry(remote).or_default(),
                            &data,
                            &mut out,
                        );
                    }
                    RpmiEvent::Broadcast { source, data, .. } => {
                        p.tap.rx(&data);
                        let key = format!("broadcast:{}", source.to_ascii_uppercase());
                        deliver(&p.name, decoders.entry(key).or_default(), &data, &mut out);
                    }
                    RpmiEvent::BroadcastSent { sent, text, .. } if !sent => {
                        p.tap.note(&format!(
                            "a broadcast did not go out: {}",
                            text.unwrap_or_default()
                        ));
                    }
                    RpmiEvent::Disconnected { link, reason, text } => {
                        if up.as_ref().is_some_and(|u| u.link == link) {
                            let u = up.take().expect("checked");
                            decoders.remove(&u.remote);
                            p.tap.note(&format!(
                                "link {link} with {} down: {reason}{}",
                                u.remote,
                                text.map(|t| format!(" ({t})")).unwrap_or_default()
                            ));
                        }
                        closing = false;
                    }
                    RpmiEvent::Error { text, code, .. } => {
                        p.tap
                            .note(&format!("adapter: {code} {}", text.unwrap_or_default()));
                    }
                    _ => {}
                }
                if !emit(&evt, out).await {
                    return;
                }
            }
            // Send what can go on the link up now.
            let t = now();
            if let Some(u) = up.as_mut() {
                let mut out = Vec::new();
                let mut rest = VecDeque::new();
                while let Some(q) = queue.pop_front() {
                    if q.to != u.remote {
                        rest.push_back(q);
                        continue;
                    }
                    p.tap.tx(&q.bytes);
                    let m = c.host.send(&u.link, &q.bytes, None);
                    if let Err(e) = c.send(&m).await {
                        break 'conn format!("write failed: {e}");
                    }
                    u.last = t;
                    if let Some(tok) = q.token {
                        out.push(PortEvt::Transmitted {
                            port: p.name.clone(),
                            token: tok,
                        });
                    }
                }
                queue = rest;
                if !emit(&evt, out).await {
                    return;
                }
            }
            // Hang up: idle, or another station is waiting.
            if let Some(u) = &up {
                let others = !queue.is_empty();
                let idle = t.saturating_sub(u.last);
                if !closing && ((others && idle >= SWITCH_IDLE_MS) || idle >= p.idle_ms) {
                    p.tap
                        .note(&format!("hanging up the link with {}", u.remote));
                    let m = c.host.disconnect(&u.link);
                    if let Err(e) = c.send(&m).await {
                        break 'conn format!("write failed: {e}");
                    }
                    closing = true;
                }
            }
            // Call the next station that frames wait for.
            if up.is_none() && calling.is_none() {
                if let Some(q) = queue.front() {
                    let to = q.to.clone();
                    let m = c.host.connect(&to, None, p.bandwidth);
                    let id = m.get("id").cloned().unwrap_or_default();
                    p.tap.note(&format!("calling {to}"));
                    if let Err(e) = c.send(&m).await {
                        break 'conn format!("write failed: {e}");
                    }
                    calling = Some((id, to));
                }
            }
            tokio::select! {
                ev = c.next() => match ev {
                    Ok(ev) => {
                        // `ok` and `error` answering a `connect` stand for its
                        // outcome until `connected` or `failed` comes.
                        if let RpmiEvent::Error { id: Some(id), code, text } = &ev {
                            if calling.as_ref().is_some_and(|(cid, _)| cid == id) {
                                events.push_back(RpmiEvent::Failed {
                                    id: Some(id.clone()),
                                    code: code.clone(),
                                    text: text.clone(),
                                    heard: None,
                                    snr_db: None,
                                });
                                continue;
                            }
                        }
                        events.push_back(ev);
                    }
                    Err(e) => break 'conn e,
                },
                cm = cmd.recv() => match cm {
                    None => return,
                    Some(PortCmd::Send { bytes, token, .. }) => {
                        let Some(to) = frame_dst(&bytes) else {
                            p.tap.note("a send that is not one D-RATS frame was dropped");
                            continue;
                        };
                        if to == aether_ddt2::session::CQCQCQ {
                            let ev = if can_broadcast {
                                p.tap.tx(&bytes);
                                let m = c.host.broadcast(&bytes, None);
                                if let Err(e) = c.send(&m).await {
                                    break 'conn format!("write failed: {e}");
                                }
                                token.map(|t| PortEvt::Transmitted { port: p.name.clone(), token: t })
                            } else {
                                token.map(|t| PortEvt::NotTransmitted {
                                    port: p.name.clone(),
                                    token: t,
                                    reason: "this port reaches one station at a time; chat to everyone is not carried".into(),
                                })
                            };
                            if !emit(&evt, ev.into_iter().collect()).await { return; }
                        } else if queue.len() < 500 {
                            queue.push_back(Queued { to, bytes, token });
                        } else if let Some(t) = token {
                            let ev = PortEvt::NotTransmitted { port: p.name.clone(), token: t, reason: "too many frames waiting for the modem".into() };
                            if !emit(&evt, vec![ev]).await { return; }
                        }
                    }
                    Some(PortCmd::Withdraw { token }) => {
                        let before = queue.len();
                        queue.retain(|q| q.token != Some(token));
                        if queue.len() < before {
                            let ev = PortEvt::NotTransmitted { port: p.name.clone(), token, reason: "cancelled".into() };
                            if !emit(&evt, vec![ev]).await { return; }
                        }
                    }
                    // Channel sense, holds and frame formats are the modem's.
                    Some(_) => {}
                },
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        };
        p.tap.note(&format!("lost: {lost}"));
        let mut out = vec![state("backoff", lost)];
        for q in queue.drain(..) {
            if let Some(t) = q.token {
                out.push(PortEvt::NotTransmitted {
                    port: p.name.clone(),
                    token: t,
                    reason: "the modem connection was lost".into(),
                });
            }
        }
        if !emit(&evt, out).await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modems_and_their_default_addresses() {
        use radiopost_mercury::bridge::Dialect;
        assert_eq!(
            Modem::from_config("vara-fm", None).unwrap(),
            Modem::Bridge {
                dialect: Dialect::VaraFm,
                address: "127.0.0.1:8300".into()
            }
        );
        assert_eq!(
            Modem::from_config("adapter", None).unwrap(),
            Modem::Adapter {
                address: "127.0.0.1:8600".into()
            }
        );
        assert_eq!(
            Modem::from_config("aether", Some("127.0.0.1:8400")).unwrap(),
            Modem::Bridge {
                dialect: Dialect::VaraHf,
                address: "127.0.0.1:8400".into()
            }
        );
        assert!(Modem::from_config("pactor", None).is_err());
    }

    #[test]
    fn the_destination_is_read_from_the_frame() {
        let f = Frame::new(0, 1, 0, "KK4ODA", "W4DRS-1", b"hi".to_vec());
        let raw = f.encode(aether_ddt2::PayloadEncoding::Never).unwrap();
        let wire = aether_ddt2::wrap(&raw, &aether_ddt2::EscapeSet::legacy()).unwrap();
        assert_eq!(frame_dst(&wire).as_deref(), Some("W4DRS-1"));
        assert_eq!(frame_dst(b"no frame here"), None);
    }
}
