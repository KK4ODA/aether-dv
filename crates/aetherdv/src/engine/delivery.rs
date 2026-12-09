//! End-to-end receipts for messages and files between Aether DV stations
//! (ADR-0012).
//!
//! A transfer's last acknowledgement says the next station holds every
//! block ("handed off"). It does not say the object was stored, or that it
//! reached the station it was addressed to. The station that stores a
//! message addressed to it, or a file sent to it, answers with one
//! `chat::DELIVERY` frame naming the object: the message id, or the first
//! 16 hex digits of the file's SHA-256. The sender then shows it as
//! delivered, with the time and the station.
//!
//! The receipt goes only to a station known to run Aether DV: one whose
//! message asks for it (`<receipt>1</receipt>` in the form path), one heard
//! sending error-corrected frames or Aether DV frame types, or one whose
//! version reply says Aether DV. On an internet port a file receipt is sent
//! to any station: D-RATS ignores chat types it does not know, and the
//! frame costs no air time.
//!
//! A receipt can be lost on the air. If none has come twice
//! `receipt_wait_s` after the handoff (90 s by default), and the peer is known to run Aether DV, the sender
//! asks with one `chat::DELIVERY_QUERY` frame, up to [`MAX_QUERIES`] times
//! with the wait doubling each time. A station answers a query only for an
//! object it holds. The waiting is not kept across a restart; a receipt
//! that arrives later still counts, because it is matched in the store.

use super::*;
use aether_ddt2::session::{chat, id as session_id};
use std::collections::HashSet;

/// Queries before giving up (by default 90 s, 180 s and 360 s after the
/// handoff).
pub(super) const MAX_QUERIES: u32 = 3;
/// Hex digits of the SHA-256 that name a file.
pub(super) const SHA_DIGITS: usize = 16;
/// While others hold the channel, look again this often.
const HELD_RECHECK_MS: u64 = 5_000;

/// What a receipt or query names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Object {
    /// A message, by its id (`path/mid`).
    Message(String),
    /// A file, by the first [`SHA_DIGITS`] hex digits of its SHA-256.
    File(String),
}

impl Object {
    fn token(&self) -> String {
        match self {
            Object::Message(m) => format!("M {m}"),
            Object::File(s) => format!("F {s}"),
        }
    }

    fn describe(&self) -> String {
        match self {
            Object::Message(m) => format!("message {m}"),
            Object::File(s) => format!("file {s}"),
        }
    }
}

/// A receipt: the object, the station that stored it, and when (unix secs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Receipt {
    pub obj: Object,
    pub by: String,
    pub at_secs: i64,
}

pub(super) fn encode_receipt(r: &Receipt) -> Vec<u8> {
    format!("1 {} {} {}", r.obj.token(), r.by, r.at_secs).into_bytes()
}

pub(super) fn encode_query(obj: &Object) -> Vec<u8> {
    format!("1 {}", obj.token()).into_bytes()
}

fn word_ok(w: &str) -> bool {
    !w.is_empty() && w.len() <= 64 && w.chars().all(|c| c.is_ascii_graphic())
}

fn decode_object(kind: &str, name: &str) -> Option<Object> {
    match kind {
        "M" if word_ok(name) => Some(Object::Message(name.to_string())),
        "F" if name.len() >= SHA_DIGITS
            && name.len() <= 64
            && name.chars().all(|c| c.is_ascii_hexdigit()) =>
        {
            Some(Object::File(name.to_ascii_lowercase()))
        }
        _ => None,
    }
}

pub(super) fn decode_receipt(payload: &[u8]) -> Option<Receipt> {
    let text = std::str::from_utf8(payload).ok()?;
    let w: Vec<&str> = text.split_ascii_whitespace().collect();
    match w.as_slice() {
        ["1", kind, name, by, at, ..] if word_ok(by) && by.len() <= 8 => Some(Receipt {
            obj: decode_object(kind, name)?,
            by: by.to_ascii_uppercase(),
            at_secs: at.parse().ok()?,
        }),
        _ => None,
    }
}

pub(super) fn decode_query(payload: &[u8]) -> Option<Object> {
    let text = std::str::from_utf8(payload).ok()?;
    let w: Vec<&str> = text.split_ascii_whitespace().collect();
    match w.as_slice() {
        ["1", kind, name, ..] => decode_object(kind, name),
        _ => None,
    }
}

/// A handed-off object whose receipt has not come yet.
#[derive(Debug)]
struct Awaiting {
    port: String,
    peer: String,
    obj: Object,
    queries: u32,
    /// Ask (or give up) at this engine time.
    next_at: u64,
}

#[derive(Debug)]
pub(super) struct Delivery {
    /// First query this long after the handoff: twice `receipt_wait_s`. A
    /// receipt through a repeater waits for the channel and the radio's
    /// hold-off, as a chat receipt does (ADR-0011).
    query_first_ms: u64,
    awaiting: Vec<Awaiting>,
    /// Stations known to run Aether DV (upper case).
    aether: HashSet<String>,
}

impl Delivery {
    pub(super) fn new(
        receipt_wait_s: u64,
        known_aether: impl IntoIterator<Item = String>,
    ) -> Delivery {
        Delivery {
            query_first_ms: 2 * receipt_wait_s * 1000,
            awaiting: Vec::new(),
            aether: known_aether
                .into_iter()
                .map(|c| c.to_ascii_uppercase())
                .collect(),
        }
    }
}

impl Engine {
    pub(super) fn is_aether(&self, call: &str) -> bool {
        self.delivery.aether.contains(&call.to_ascii_uppercase())
    }

    pub(super) fn note_aether(&mut self, call: &str) {
        let call = call.to_ascii_uppercase();
        if call != self.station.callsign && self.delivery.aether.insert(call.clone()) {
            self.log(
                "debug",
                None,
                &format!("{call} runs Aether DV; receipts will be exchanged"),
            );
        }
    }

    fn is_internet(&self, port: &str) -> bool {
        self.ports
            .get(port)
            .is_some_and(|p| p.path_kind == "internet")
    }

    /// Send one delivery frame. Error-corrected on a radio port, whatever
    /// the port's setting: only Aether DV reads these types, and Aether DV
    /// always reads error-corrected frames.
    fn send_delivery_frame(&mut self, port: &str, dst: &str, kind: u8, payload: Vec<u8>) {
        let me = self.station.callsign.clone();
        let f = Frame::new(0, session_id::CHAT, kind, &me, dst, payload);
        let link = (!self.is_internet(port)).then_some(LinkMode::Ecc);
        let sent = match (self.ports.get(port), to_wire(&f, PayloadEncoding::Never)) {
            (Some(p), Ok(bytes)) => {
                p.tx.try_send(PortCmd::Send {
                    bytes,
                    priority: Priority::Control,
                    token: None,
                    link,
                    receipts: Vec::new(),
                })
                .is_ok()
            }
            _ => false,
        };
        if !sent {
            self.log(
                "warn",
                Some(port),
                &format!("delivery frame to {dst} not sent: the port is closed or full"),
            );
        }
    }

    /// Tell `to` that `r.obj` was stored.
    pub(super) fn send_delivery_receipt(&mut self, port: &str, to: &str, r: &Receipt) {
        self.send_delivery_frame(port, to, chat::DELIVERY, encode_receipt(r));
        self.log(
            "info",
            Some(port),
            &format!(
                "receipt for {} sent to {to} (stored by {})",
                r.obj.describe(),
                r.by
            ),
        );
    }

    /// Whether a station that sent us `obj` should get a receipt.
    pub(super) fn owes_receipt(&self, port: &str, peer: &str, asked: bool, file: bool) -> bool {
        asked
            || self.is_aether(peer)
            || (file
                && (self.is_internet(port)
                    || self
                        .ports
                        .get(port)
                        .is_some_and(|p| p.path_kind == "rf_link")))
    }

    /// `obj` went to `peer` and every block was acknowledged: wait for its
    /// receipt.
    pub(super) fn delivery_awaits(&mut self, port: &str, peer: &str, obj: Object) {
        let next_at = self.now() + self.delivery.query_first_ms;
        self.delivery
            .awaiting
            .retain(|a| !(a.obj == obj && a.peer == peer));
        self.delivery.awaiting.push(Awaiting {
            port: port.into(),
            peer: peer.into(),
            obj,
            queries: 0,
            next_at,
        });
    }

    pub(super) fn delivery_tick(&mut self) {
        let now = self.now();
        let mut i = 0;
        while i < self.delivery.awaiting.len() {
            if self.delivery.awaiting[i].next_at > now {
                i += 1;
                continue;
            }
            let (port, peer, queries) = {
                let a = &self.delivery.awaiting[i];
                (a.port.clone(), a.peer.clone(), a.queries)
            };
            if !self.ports.contains_key(&port) {
                self.delivery.awaiting.swap_remove(i);
                continue;
            }
            if self.xfers.port_paused(&port) {
                self.delivery.awaiting[i].next_at = now + HELD_RECHECK_MS;
                i += 1;
                continue;
            }
            let a = self.delivery.awaiting.swap_remove(i);
            if queries >= MAX_QUERIES || !self.is_aether(&peer) {
                if self.is_aether(&peer) {
                    self.log(
                        "warn",
                        Some(&port),
                        &format!(
                            "no receipt from {peer} for {} after {queries} queries; it stays handed off",
                            a.obj.describe()
                        ),
                    );
                }
                continue;
            }
            self.send_delivery_frame(&port, &peer, chat::DELIVERY_QUERY, encode_query(&a.obj));
            self.log(
                "info",
                Some(&port),
                &format!(
                    "no receipt yet from {peer} for {}; asking ({} of {MAX_QUERIES})",
                    a.obj.describe(),
                    queries + 1
                ),
            );
            self.delivery.awaiting.push(Awaiting {
                queries: queries + 1,
                next_at: now + (self.delivery.query_first_ms << (queries + 1)),
                ..a
            });
        }
    }

    /// Receipt and query frames (ADR-0012). Returns true if `f` was one,
    /// handled here: the station logic does not see it. Also notes who runs
    /// Aether DV.
    pub(super) fn delivery_on_frame(&mut self, port: &str, f: &Frame, ecc: bool) -> bool {
        let src = String::from_utf8_lossy(&f.src).to_ascii_uppercase();
        if src == self.station.callsign {
            return false;
        }
        // Only Aether DV sends error-corrected frames, and only Aether DV
        // reaches another station through an RPMI modem.
        if ecc
            || self
                .ports
                .get(port)
                .is_some_and(|p| p.path_kind == "rf_link")
        {
            self.note_aether(&src);
        }
        if f.session != session_id::CHAT {
            return false;
        }
        match f.kind {
            // Chat receipts are handled in `receipts`.
            chat::RECEIPT => {
                self.note_aether(&src);
                return false;
            }
            chat::DELIVERY | chat::DELIVERY_QUERY => self.note_aether(&src),
            _ => return false,
        }
        if !f.dst.eq_ignore_ascii_case(self.station.callsign.as_bytes()) {
            // Another station's receipt, heard on a shared channel.
            return true;
        }
        if f.kind == chat::DELIVERY {
            match decode_receipt(&f.payload) {
                Some(r) => self.on_delivery_receipt(port, &src, r),
                None => self.log(
                    "warn",
                    Some(port),
                    &format!("unreadable receipt from {src}"),
                ),
            }
        } else {
            match decode_query(&f.payload) {
                Some(obj) => self.on_delivery_query(port, &src, obj),
                None => self.log("warn", Some(port), &format!("unreadable query from {src}")),
            }
        }
        true
    }

    /// A message we relayed was delivered: pass the receipt to the station
    /// we had it from, on the port it came in on.
    fn on_relayed_delivered(&mut self, m: &aether_store::MessageRow, r: &Receipt) {
        if m.src.eq_ignore_ascii_case(&self.station.callsign) {
            return;
        }
        let Some((from, port)) = self.received_from(&m.id) else {
            self.log(
                "warn",
                None,
                &format!("relayed message {} delivered, but where it came from is not recorded; receipt not passed back", m.mid),
            );
            return;
        };
        if !self.ports.contains_key(&port) {
            self.log(
                "warn",
                None,
                &format!("relayed message {} delivered; port {port} to {from} is closed, so the receipt waits for {from} to ask", m.mid),
            );
            return;
        }
        self.send_delivery_receipt(&port, &from, r);
    }

    /// The station and port a message came to us from.
    pub(super) fn received_from(&self, id: &str) -> Option<(String, String)> {
        self.store
            .message_events(id)
            .ok()?
            .into_iter()
            .find(|e| e.state == "received")
            .and_then(|e| Some((e.hop?, e.port_id?)))
    }

    fn on_delivery_receipt(&mut self, port: &str, from: &str, r: Receipt) {
        let at_ms = r.at_secs.saturating_mul(1000);
        self.delivery
            .awaiting
            .retain(|a| !(a.obj == r.obj && a.peer.eq_ignore_ascii_case(from)));
        match &r.obj {
            Object::Message(mid) => {
                let Ok(Some(m)) = self.store.message_by_mid(mid) else {
                    self.log(
                        "info",
                        Some(port),
                        &format!("receipt from {from} for unknown message {mid}"),
                    );
                    return;
                };
                if m.state == "delivered" {
                    return;
                }
                if !matches!(m.state.as_str(), "handed_off" | "sending" | "queued") {
                    self.log(
                        "info",
                        Some(port),
                        &format!(
                            "receipt from {from} for message {mid}, which is {}; ignored",
                            m.state
                        ),
                    );
                    return;
                }
                let path_kind = self
                    .ports
                    .get(port)
                    .map(|p| p.path_kind)
                    .unwrap_or("rf_slow");
                let reason = format!("stored by {} at {}", r.by, fmt_utc(at_ms));
                self.message_state(
                    &m.id,
                    "delivered",
                    Some("sent"),
                    Some(&reason),
                    Some(messages::Via::new(
                        port,
                        path_kind,
                        Some((&r.by, "receipt")),
                    )),
                );
                self.log(
                    "info",
                    Some(port),
                    &format!("message {mid} delivered: {reason}"),
                );
                self.on_relayed_delivered(&m, &r);
            }
            Object::File(sha) => {
                let ids = self
                    .store
                    .set_transfer_receipt(sha, from, &r.by, at_ms)
                    .unwrap_or_default();
                if ids.is_empty() {
                    self.log(
                        "info",
                        Some(port),
                        &format!("receipt from {from} for file {sha}: no matching transfer"),
                    );
                }
                for id in ids {
                    if let Ok(Some(t)) = self.store.transfer(&id) {
                        self.log(
                            "info",
                            Some(port),
                            &format!("{} delivered: stored by {}", t.filename, r.by),
                        );
                        let saved = self.saved_files.get(&t.id).cloned();
                        self.publish("transfer.progress", transfer_json(&t, saved.as_ref()));
                    }
                }
            }
        }
    }

    fn on_delivery_query(&mut self, port: &str, from: &str, obj: Object) {
        let me = self.station.callsign.clone();
        let receipt = match &obj {
            Object::Message(mid) => match self.store.message_by_mid(mid) {
                Ok(Some(m)) if m.folder == "inbox" => Some(Receipt {
                    obj: obj.clone(),
                    by: me,
                    at_secs: m.created_at / 1000,
                }),
                // A message we relayed: answer once its addressee has.
                Ok(Some(m)) if m.state == "delivered" => {
                    self.delivered_by(&m.id).map(|(by, at)| Receipt {
                        obj: obj.clone(),
                        by,
                        at_secs: at / 1000,
                    })
                }
                _ => None,
            },
            Object::File(sha) => self
                .store
                .received_object(sha, from)
                .ok()
                .flatten()
                .map(|at| Receipt {
                    obj: obj.clone(),
                    by: me,
                    at_secs: at / 1000,
                }),
        };
        match receipt {
            Some(r) => self.send_delivery_receipt(port, from, &r),
            None => self.log(
                "info",
                Some(port),
                &format!(
                    "{from} asked about {}, which is not stored here; not answered",
                    obj.describe()
                ),
            ),
        }
    }

    /// The station and time named by message `id`'s receipt, if it has one.
    pub(super) fn delivered_by(&self, id: &str) -> Option<(String, i64)> {
        self.store
            .message_events(id)
            .ok()?
            .into_iter()
            .rev()
            .find(|e| e.state == "delivered" && e.evidence.as_deref() == Some("receipt"))
            .and_then(|e| e.hop.map(|h| (h, e.at)))
    }
}

/// `2026-12-09 14:05 UTC`
pub(super) fn fmt_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_and_queries_round_trip() {
        let r = Receipt {
            obj: Object::Message("KK4ODA.2a.ff".into()),
            by: "W4DRS".into(),
            at_secs: 1_765_290_000,
        };
        assert_eq!(encode_receipt(&r), b"1 M KK4ODA.2a.ff W4DRS 1765290000");
        assert_eq!(decode_receipt(&encode_receipt(&r)), Some(r));
        let f = Receipt {
            obj: Object::File("0123456789abcdef".into()),
            by: "KK4ODA".into(),
            at_secs: 5,
        };
        assert_eq!(decode_receipt(&encode_receipt(&f)), Some(f.clone()));
        assert_eq!(decode_query(&encode_query(&f.obj)), Some(f.obj));
        // Upper-case hex reads the same.
        assert_eq!(
            decode_query(b"1 F 0123456789ABCDEF"),
            Some(Object::File("0123456789abcdef".into()))
        );
    }

    #[test]
    fn bad_receipts_are_refused() {
        for bad in [
            &b""[..],
            b"2 M KK4ODA.1.2 W4DRS 5",
            b"1 X KK4ODA.1.2 W4DRS 5",
            b"1 F 0123 W4DRS 5",
            b"1 F 0123456789abcdeg W4DRS 5",
            b"1 M KK4ODA.1.2 W4DRS",
            b"1 M KK4ODA.1.2 W4DRS soon",
            b"1 M KK4ODA.1.2 TOOLONGCALL 5",
            b"\xff\xfe",
        ] {
            assert_eq!(decode_receipt(bad), None, "{bad:?}");
        }
        assert_eq!(decode_query(b"1 M"), None);
    }

    #[test]
    fn utc_times_are_civil() {
        assert_eq!(fmt_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(fmt_utc(1_765_290_300_000), "2025-12-09 14:25 UTC");
        assert_eq!(fmt_utc(951_782_400_000), "2000-02-29 00:00 UTC");
    }
}
