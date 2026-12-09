//! Store-and-forward relays for messages (design note 13 §2, steps R5 and
//! R7).
//!
//! A message can name its route in the form path's `dst` the way D-RATS
//! does (`msgrouting.py`, `gratuitous_next_hop`): `RELAY;FINAL`, at most
//! [`MAX_ROUTE`] stations. Each station appends its call to the path's
//! hops when it receives the message, so the next hop is the route entry
//! after the hops so far (not counting the origin). A message addressed
//! to one station other than us is relayed straight to it.
//!
//! A station relays only when its operator turned relaying on. It keeps a
//! relayed message in its outbox, holds it until the next station has been
//! heard on some port within [`HEARD_MS`], and sends it there with the
//! normal form transfer. On radio ports it applies the operator's limits:
//! the largest message, and messages per hour. A failed transfer is tried
//! again the next time the station is heard. A message not forwarded
//! within the hold time expires. The addressee's receipt (ADR-0012) comes
//! back to the relay, which passes it to the station it had the message
//! from.

use std::collections::{HashMap, VecDeque};

use aether_forms::Form;
use serde::{Deserialize, Serialize};

use super::*;

const KEY: &str = "relay";
/// Most stations in a route, the addressee included.
pub const MAX_ROUTE: usize = 3;
/// Most stations a relayed message may already have passed through,
/// origin included (design note 13: hop limit 4).
const MAX_HOPS: usize = 4;
/// A next hop heard within this long counts as reachable.
const HEARD_MS: i64 = 60 * 60 * 1000;
/// Held messages are looked at again this often.
const CHECK_MS: u64 = 30_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct RelaySettings {
    pub enabled: bool,
    /// Largest message sent on a radio port, in bytes of form XML.
    pub max_rf_bytes: u32,
    /// Most relayed messages sent on radio ports in any hour.
    pub per_hour_rf: u32,
    /// A message not forwarded in this long expires.
    pub hold_hours: u32,
}

impl Default for RelaySettings {
    fn default() -> Self {
        RelaySettings {
            enabled: false,
            max_rf_bytes: 8 * 1024,
            per_hour_rf: 10,
            hold_hours: 24,
        }
    }
}

impl RelaySettings {
    fn check(&self) -> Result<(), ApiError> {
        let bad = |m: &str| Err(ApiError::new(E_INVALID, m));
        if !(512..=262_144).contains(&self.max_rf_bytes) {
            return bad("the largest message on a radio port must be 0.5 to 256 KB");
        }
        if !(1..=120).contains(&self.per_hour_rf) {
            return bad("messages per hour on radio ports must be 1 to 120");
        }
        if !(1..=168).contains(&self.hold_hours) {
            return bad("a message can be held 1 to 168 hours");
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(super) struct Relay {
    pub settings: RelaySettings,
    /// When relayed messages went out on radio ports (engine time).
    rf_sent: VecDeque<u64>,
    next_check: u64,
    /// Why each held message waits, so a reason is recorded once.
    held: HashMap<String, String>,
    /// When a relayed transfer last failed (Unix ms): the message waits
    /// until its next station is heard after that, so a station that is
    /// down is not sent the message again on every check.
    failed_at: HashMap<String, i64>,
}

/// The stations in a `dst`: `A;B;C`, upper case, blanks dropped.
pub(super) fn route(dst: &str) -> Vec<String> {
    dst.split(';')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The addressee of a `dst`: its last station.
pub(super) fn final_dst(dst: &str) -> String {
    route(dst).pop().unwrap_or_default()
}

/// D-RATS `gratuitous_next_hop`: the route entry after the hops so far,
/// origin excluded, if the hops follow the route.
fn source_route_next(route: &[String], hops: &[String]) -> Option<String> {
    let done = hops.get(1..).unwrap_or(&[]);
    if done.len() >= route.len() {
        return None;
    }
    done.iter()
        .zip(route)
        .all(|(h, r)| h.eq_ignore_ascii_case(r))
        .then(|| route[done.len()].clone())
}

/// Where a message we hold goes next: by its source route, else straight
/// to its addressee.
pub(super) fn next_hop(dst: &str, hops: &[String]) -> Option<String> {
    let r = route(dst);
    match r.len() {
        0 => None,
        1 => Some(r[0].clone()),
        _ => source_route_next(&r, hops),
    }
}

/// `KK4ODA;W4DRS` as the app shows it: `W4DRS via KK4ODA`.
pub(super) fn describe_dst(dst: &str) -> String {
    let mut r = route(dst);
    match r.pop() {
        Some(last) if !r.is_empty() => format!("{last} via {}", r.join(", ")),
        Some(last) => last,
        None => String::new(),
    }
}

impl Engine {
    pub(super) fn load_relay_settings(&mut self) {
        if let Some(text) = self.store.setting(KEY).ok().flatten() {
            match serde_json::from_str::<RelaySettings>(&text) {
                Ok(s) => self.relay.settings = s,
                Err(e) => self.log(
                    "error",
                    None,
                    &format!("relay settings could not be read ({e}); relaying is off"),
                ),
            }
        }
        if self.relay.settings.enabled {
            self.log("info", None, "relaying messages for other stations is on");
        }
    }

    pub(super) fn relay_settings_json(&self) -> Value {
        let s = &self.relay.settings;
        let held = self
            .store
            .messages(Some("outbox"), 1000, 0)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| self.is_relayed(m) && m.state == "queued")
            .count();
        json!({
            "enabled": s.enabled, "maxRfBytes": s.max_rf_bytes, "perHourRf": s.per_hour_rf,
            "holdHours": s.hold_hours, "held": held,
            "sentRfLastHour": self.rf_sent_last_hour(),
        })
    }

    pub(super) fn relay_set(&mut self, v: &Value) -> Result<Value, ApiError> {
        let mut s = self.relay.settings.clone();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            s.enabled = b;
        }
        let num = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .map(|n| n.min(u32::MAX as u64) as u32)
        };
        if let Some(n) = num("maxRfBytes") {
            s.max_rf_bytes = n;
        }
        if let Some(n) = num("perHourRf") {
            s.per_hour_rf = n;
        }
        if let Some(n) = num("holdHours") {
            s.hold_hours = n;
        }
        s.check()?;
        let text =
            serde_json::to_string(&s).map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        self.store
            .set_setting(KEY, &text, unix_ms())
            .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        if s.enabled != self.relay.settings.enabled {
            self.log(
                "info",
                None,
                if s.enabled {
                    "relaying messages for other stations is on"
                } else {
                    "relaying messages for other stations is off; messages already held are still forwarded"
                },
            );
        }
        self.relay.settings = s;
        self.relay.next_check = 0;
        Ok(self.relay_settings_json())
    }

    /// A message in our outbox that another station originated.
    pub(super) fn is_relayed(&self, m: &aether_store::MessageRow) -> bool {
        !m.src.eq_ignore_ascii_case(&self.station.callsign)
    }

    fn rf_sent_last_hour(&self) -> usize {
        let now = self.now();
        self.relay
            .rf_sent
            .iter()
            .filter(|&&t| now.saturating_sub(t) < 3_600_000)
            .count()
    }

    /// A message for another station arrived from `peer` on `port`, already
    /// with our call appended to its hops. Returns true if we took it to
    /// relay; false leaves it to the inbox, as before relays.
    pub(super) fn relay_accept(
        &mut self,
        port: &str,
        peer: &str,
        form: &Form,
        xml: &str,
        mid: &str,
    ) -> bool {
        let me = self.station.callsign.clone();
        let dst = form.path.dst.clone().unwrap_or_default();
        let why_not = if !self.relay.settings.enabled {
            Some("relaying is off".to_string())
        } else if form.path.hops.len() > MAX_HOPS + 1 {
            Some(format!(
                "it has passed through {} stations; the limit is {MAX_HOPS}",
                form.path.hops.len() - 1
            ))
        } else if form.path.hops[..form.path.hops.len().saturating_sub(1)]
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&me))
        {
            Some("it has been here before (a loop)".to_string())
        } else {
            match next_hop(&dst, &form.path.hops) {
                None => Some(format!("its route {dst} does not continue from here")),
                Some(n) if n.eq_ignore_ascii_case(&me) => {
                    Some(format!("its route {dst} names this station twice"))
                }
                Some(n) if form.path.hops.iter().any(|h| h.eq_ignore_ascii_case(&n)) => {
                    Some(format!("its next station {n} has already had it"))
                }
                Some(_) => None,
            }
        };
        if let Some(why) = why_not {
            self.log(
                "warn",
                Some(port),
                &format!(
                    "message {mid} from {peer} is for {}; not relayed: {why}. Kept in the inbox.",
                    describe_dst(&dst)
                ),
            );
            return false;
        }
        let now = unix_ms();
        let m = aether_store::MessageRow {
            id: uuid::Uuid::now_v7().to_string(),
            mid: mid.to_string(),
            folder: "outbox".into(),
            form_id: Some(form.id.clone()),
            subject: Some(form.subject()),
            src: form.sender(),
            dst: dst.clone(),
            priority: "routine".into(),
            xml: xml.to_string(),
            state: "queued".into(),
            state_reason: Some(format!("relaying for {}", form.sender())),
            attempts: 0,
            created_at: now,
            updated_at: now,
        };
        let path_kind = self
            .ports
            .get(port)
            .map(|p| p.path_kind)
            .unwrap_or("rf_slow");
        let ev = aether_store::MessageEvent {
            at: now,
            state: "received".into(),
            hop: Some(peer.to_string()),
            port_id: Some(port.to_string()),
            path_kind: Some(path_kind.into()),
            detail: Some(json!({ "reason": "taken to relay" }).to_string()),
            ..aether_store::MessageEvent::default()
        };
        if let Err(e) = self.store.insert_message(&m, &ev) {
            self.log(
                "error",
                Some(port),
                &format!("cannot store message to relay: {e}"),
            );
            return false;
        }
        self.log(
            "info",
            Some(port),
            &format!(
                "relaying message {mid} from {} for {}: {}",
                m.src,
                describe_dst(&dst),
                m.subject.as_deref().unwrap_or("")
            ),
        );
        self.publish(
            "message.state",
            json!({ "message": messages::summary_json(&m), "event": messages::event_json(&ev) }),
        );
        self.relay.next_check = 0;
        true
    }

    /// Look at held messages: now and then, and at once when a station is
    /// heard or the settings change.
    pub(super) async fn relay_tick(&mut self) {
        let now = self.now();
        if now < self.relay.next_check {
            return;
        }
        self.relay.next_check = now + CHECK_MS;
        let held: Vec<aether_store::MessageRow> = self
            .store
            .messages(Some("outbox"), 1000, 0)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.state == "queued" && self.is_relayed(m))
            .collect();
        for m in held {
            self.relay_try(m).await;
        }
    }

    /// A station was heard: held messages for it may go now.
    pub(super) fn relay_heard(&mut self) {
        if !self.relay.held.is_empty() {
            self.relay.next_check = 0;
        }
    }

    fn relay_hold(&mut self, m: &aether_store::MessageRow, why: String) {
        if self.relay.held.get(&m.id) == Some(&why) {
            return;
        }
        self.relay.held.insert(m.id.clone(), why.clone());
        self.log(
            "info",
            None,
            &format!("relayed message {} held: {why}", m.mid),
        );
        self.message_state(&m.id, "queued", None, Some(&why), None);
    }

    async fn relay_try(&mut self, m: aether_store::MessageRow) {
        if self
            .xfer_meta
            .values()
            .any(|x| x.message_id.as_deref() == Some(m.id.as_str()))
        {
            return;
        }
        let hold_ms = i64::from(self.relay.settings.hold_hours) * 3_600_000;
        if unix_ms() - m.created_at > hold_ms {
            self.relay.held.remove(&m.id);
            let why = format!(
                "not forwarded within {} hours",
                self.relay.settings.hold_hours
            );
            self.log(
                "warn",
                None,
                &format!("relayed message {} expired: {why}", m.mid),
            );
            self.message_state(&m.id, "expired", None, Some(&why), None);
            return;
        }
        let hops = Form::parse(&m.xml).map(|f| f.path.hops).unwrap_or_default();
        let Some(next) = next_hop(&m.dst, &hops) else {
            self.relay.held.remove(&m.id);
            self.message_state(
                &m.id,
                "failed",
                None,
                Some(&format!("its route {} does not continue from here", m.dst)),
                None,
            );
            return;
        };
        // Where the next station was heard most recently, if lately.
        let heard = self
            .store
            .stations()
            .unwrap_or_default()
            .into_iter()
            .find(|(c, ..)| c.eq_ignore_ascii_case(&next))
            .and_then(|(_, at, _, port)| Some((at, port?)));
        let failed_at = self.relay.failed_at.get(&m.id).copied();
        let port = match heard {
            Some((at, _)) if failed_at.is_some_and(|f| at <= f) => {
                self.relay_hold(
                    &m,
                    format!("the last try failed; waiting for {next} to be heard again"),
                );
                return;
            }
            Some((at, port)) if unix_ms() - at < HEARD_MS && self.ports.contains_key(&port) => port,
            _ => {
                self.relay_hold(&m, format!("waiting for {next} to be heard"));
                return;
            }
        };
        let rf = self
            .ports
            .get(&port)
            .is_some_and(|p| p.path_kind != "internet");
        if rf && m.xml.len() > self.relay.settings.max_rf_bytes as usize {
            self.relay_hold(
                &m,
                format!(
                    "{next} was last heard on radio port {port}, and the message ({} bytes) is over the relay limit of {} bytes for radio ports",
                    m.xml.len(),
                    self.relay.settings.max_rf_bytes
                ),
            );
            return;
        }
        if rf && self.rf_sent_last_hour() >= self.relay.settings.per_hour_rf as usize {
            self.relay_hold(
                &m,
                format!(
                    "the relay limit of {} messages an hour on radio ports is reached",
                    self.relay.settings.per_hour_rf
                ),
            );
            return;
        }
        self.relay.held.remove(&m.id);
        let path_kind = self.ports[&port].path_kind;
        self.message_state(
            &m.id,
            "queued",
            None,
            Some(&format!("relaying for {} to {next}", m.src)),
            Some(messages::Via::new(&port, path_kind, None)),
        );
        let name = Form::parse(&m.xml)
            .map(|f| f.title)
            .unwrap_or_else(|_| "Form".into());
        match self
            .start_transfer(
                &port,
                &next,
                Class::Form,
                &name,
                m.xml.as_bytes(),
                Some(m.id.clone()),
            )
            .await
        {
            Ok(_) => {
                if rf {
                    let now = self.now();
                    self.relay.rf_sent.push_back(now);
                    while self.relay.rf_sent.len() > 512 {
                        self.relay.rf_sent.pop_front();
                    }
                }
                self.log(
                    "info",
                    Some(&port),
                    &format!("relaying message {} for {} to {next}", m.mid, m.src),
                );
            }
            Err(e) => self.relay_hold(
                &m,
                format!("could not start the transfer to {next}: {}", e.message),
            ),
        }
    }

    /// Put a relayed message back in the queue and try it at once (the
    /// operator's **Retry**).
    pub(super) fn relay_requeue(&mut self, id: &str, why: &str) {
        self.relay.failed_at.remove(id);
        self.relay.held.insert(id.to_string(), why.to_string());
        self.message_state(id, "queued", Some("outbox"), Some(why), None);
        self.relay.next_check = 0;
    }

    /// A relayed message's transfer failed: hold it until its next station
    /// is heard again. Returns true if it was a relayed message.
    pub(super) fn relay_transfer_failed(&mut self, id: &str, reason: Option<&str>) -> bool {
        let Ok(Some(m)) = self.store.message(id) else {
            return false;
        };
        if !self.is_relayed(&m) || reason == Some("cancelled") {
            return false;
        }
        let why = format!(
            "the transfer failed ({}); it is tried again when the station is heard",
            reason.unwrap_or("no reason given")
        );
        self.relay.failed_at.insert(m.id.clone(), unix_ms());
        self.relay.held.insert(m.id.clone(), why.clone());
        self.message_state(&m.id, "queued", None, Some(&why), None);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn routes_follow_drats_gratuitous_next_hop() {
        assert_eq!(route(" kk4oda ; W4DRS;"), v(&["KK4ODA", "W4DRS"]));
        assert_eq!(final_dst("KK4ODA;W4DRS"), "W4DRS");
        // At the relay: hops are origin, relay.
        assert_eq!(
            next_hop("RELAY;EOC", &v(&["ORIGIN", "RELAY"])),
            Some("EOC".into())
        );
        // Two relays.
        assert_eq!(
            next_hop("R1;R2;EOC", &v(&["ORIGIN", "R1"])),
            Some("R2".into())
        );
        assert_eq!(
            next_hop("R1;R2;EOC", &v(&["ORIGIN", "R1", "R2"])),
            Some("EOC".into())
        );
        // Off the route, or at its end.
        assert_eq!(next_hop("R1;EOC", &v(&["ORIGIN", "R9"])), None);
        assert_eq!(next_hop("R1;EOC", &v(&["ORIGIN", "R1", "EOC"])), None);
        // A single addressee: straight to it.
        assert_eq!(
            next_hop("EOC", &v(&["ORIGIN", "RELAY"])),
            Some("EOC".into())
        );
        assert_eq!(describe_dst("R1;R2;EOC"), "EOC via R1, R2");
        assert_eq!(describe_dst("EOC"), "EOC");
    }

    #[test]
    fn settings_are_checked() {
        assert!(RelaySettings::default().check().is_ok());
        assert!(!RelaySettings::default().enabled);
        let bad = RelaySettings {
            per_hour_rf: 0,
            ..RelaySettings::default()
        };
        assert!(bad.check().is_err());
        let old: RelaySettings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(old.max_rf_bytes, 8192);
    }
}
