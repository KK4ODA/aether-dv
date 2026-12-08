//! Receipts for chat lines between Aether DV stations (ADR-0011).
//!
//! A chat line to one station, sent error-corrected (ADR-0010), carries a
//! non-zero DDT2 `seq` if the port's `chat_sends` is above 0. Only Aether
//! DV reads error-corrected frames, so the addressee is Aether DV: it owes
//! a receipt naming that `seq` and shows a resent line only once. It holds
//! the receipts it owes a station for [`RIDE_MS`]: a chat line it sends to
//! that station in that time carries them in front of its frame
//! ([`crate::ports::with_receipts`]); otherwise one `chat::RECEIPT` frame
//! (error-corrected) names them all. Without a receipt the sender sends the
//! line again, up to `chat_sends` times in all, and the operator can send
//! it once more. D-RATS chat and broadcast chat stay as they were.

use super::*;
use crate::ports::MAX_RECEIPTS;
use aether_ddt2::session::{chat, id as session_id, CQCQCQ};

/// Largest `chat_sends`: the first transmission and two resends.
pub const MAX_CHAT_SENDS: u32 = 3;
/// How long receipts wait for a chat line to the same station to ride on.
/// Short: the sender waits for the receipt, and operators rarely answer
/// within seconds (2026-12-08: it was 10 s).
const RIDE_MS: u64 = 2_000;
/// A line without a receipt can be sent again, and a receipt that arrives
/// after we gave up still counts, this long.
const LATE_MS: u64 = 86_400_000;
/// Received lines remembered so a resent copy is shown only once.
const SEEN_MS: u64 = 1_800_000;
/// While others hold the channel, look again this often.
const HELD_RECHECK_MS: u64 = 5_000;

/// The `seq` naming chat line `id` in its frames (never 0).
pub(super) fn seq_for(id: i64) -> u16 {
    ((id - 1).rem_euclid(65_535) + 1) as u16
}

#[derive(Debug)]
pub(super) struct Pending {
    port: String,
    dst: String,
    seq: u16,
    bytes: Vec<u8>,
    sends: u32,
    /// Give up after this many transmissions.
    max_sends: u32,
    /// Resend (or give up) at this engine time; `None` until transmitted.
    deadline: Option<u64>,
    gave_up_at: Option<u64>,
}

#[derive(Debug)]
pub(super) struct Receipts {
    /// How long a receipt may take after our transmission ends
    /// (`receipt_wait_s`, default 45 s). The addressee waits for the
    /// channel and its hold-off, and the IC-9700 held data up to 29 s
    /// through a repeater before keying (on-air test R1).
    wait_ms: u64,
    out: HashMap<i64, Pending>,
    /// (sender, seq) of lines received with a receipt request.
    seen: HashMap<(String, u16), u64>,
    /// Receipts owed, by (port, station).
    owed: HashMap<(String, String), Owed>,
}

#[derive(Debug)]
struct Owed {
    seqs: Vec<u16>,
    /// Send them on their own at this engine time.
    due: u64,
}

impl Receipts {
    pub(super) fn new(wait_s: u64) -> Receipts {
        Receipts {
            wait_ms: wait_s * 1000,
            out: HashMap::new(),
            seen: HashMap::new(),
            owed: HashMap::new(),
        }
    }
}

impl Engine {
    /// Whether a chat line from `port` to `dst` asks for a receipt.
    pub(super) fn wants_receipt(&self, port: &str, dst: &str) -> bool {
        dst != CQCQCQ
            && self
                .ports
                .get(port)
                .is_some_and(|p| p.link_mode == Some(LinkMode::Ecc) && p.chat_sends > 0)
    }

    pub(super) fn expect_receipt(
        &mut self,
        id: i64,
        port: &str,
        dst: &str,
        seq: u16,
        bytes: Vec<u8>,
    ) {
        let max_sends = self.ports.get(port).map_or(1, |p| p.chat_sends.max(1));
        self.receipts.out.insert(
            id,
            Pending {
                port: port.into(),
                dst: dst.into(),
                seq,
                bytes,
                sends: 1,
                max_sends,
                deadline: None,
                gave_up_at: None,
            },
        );
    }

    /// Live receipt state for a chat line's JSON.
    pub(super) fn receipt_fields(&self, id: i64, v: &mut Value) {
        if let Some(p) = self.receipts.out.get(&id) {
            v["receipt"] = json!(if p.gave_up_at.is_some() {
                "none"
            } else {
                "waiting"
            });
            v["sends"] = json!(p.sends);
            v["maxSends"] = json!(p.max_sends);
        } else if !v["receiptAt"].is_null() {
            v["receipt"] = json!("delivered");
        }
    }

    /// Our transmission of line `id` ended: start waiting for its receipt.
    pub(super) fn receipt_on_transmitted(&mut self, id: i64) {
        let now = self.now();
        if let Some(p) = self
            .receipts
            .out
            .get_mut(&id)
            .filter(|p| p.gave_up_at.is_none())
        {
            p.deadline = Some(now + self.receipts.wait_ms);
        }
    }

    /// Line `id` wasn't transmitted. Returns true if an earlier copy was,
    /// so the line stays "transmitted" (only the receipt is given up).
    pub(super) fn receipt_on_not_transmitted(&mut self, id: i64) -> bool {
        let now = self.now();
        match self.receipts.out.get_mut(&id) {
            Some(p) if p.sends > 1 => {
                p.gave_up_at.get_or_insert(now);
                p.deadline = None;
                true
            }
            Some(_) => {
                self.receipts.out.remove(&id);
                false
            }
            None => false,
        }
    }

    pub(super) async fn receipts_tick(&mut self) {
        let now = self.now();
        let due: Vec<(String, String)> = self
            .receipts
            .owed
            .iter()
            .filter(|(_, o)| now >= o.due)
            .map(|(k, _)| k.clone())
            .collect();
        for key in due {
            if let Some(o) = self.receipts.owed.remove(&key) {
                self.send_receipts(&key.0, &key.1, o.seqs).await;
            }
        }
        self.receipts
            .seen
            .retain(|_, &mut t| now.saturating_sub(t) < SEEN_MS);
        self.receipts.out.retain(|_, p| {
            p.gave_up_at
                .map_or(true, |t| now.saturating_sub(t) < LATE_MS)
        });
        let due: Vec<i64> = self
            .receipts
            .out
            .iter()
            .filter(|(_, p)| p.deadline.is_some_and(|d| now >= d))
            .map(|(&id, _)| id)
            .collect();
        for id in due {
            let Some(p) = self.receipts.out.get_mut(&id) else {
                continue;
            };
            if self.xfers.port_paused(&p.port) {
                // Others hold the channel: the receipt can't come yet.
                p.deadline = Some(now + HELD_RECHECK_MS);
                continue;
            }
            let (port, dst, sends, max) = (p.port.clone(), p.dst.clone(), p.sends, p.max_sends);
            if sends >= max {
                p.deadline = None;
                p.gave_up_at = Some(now);
                self.log(
                    "warn",
                    Some(&port),
                    &format!(
                        "chat line {id} to {dst}: no receipt after {sends} transmission{}",
                        if sends == 1 { "" } else { "s" }
                    ),
                );
            } else {
                p.sends += 1;
                p.deadline = None;
                let bytes = p.bytes.clone();
                self.log(
                    "info",
                    Some(&port),
                    &format!(
                        "chat line {id} to {dst}: no receipt, sending again ({} of {max})",
                        sends + 1
                    ),
                );
                if let Some(ps) = self.ports.get(&port) {
                    let _ = ps
                        .tx
                        .send(PortCmd::Send {
                            bytes,
                            priority: Priority::Chat,
                            token: Some(id),
                            link: Some(LinkMode::Ecc),
                            receipts: Vec::new(),
                        })
                        .await;
                }
            }
            self.republish_chat(id, None);
        }
    }

    /// `chat.resend`: send a line that got no receipt once more.
    pub(super) async fn chat_resend(&mut self, id: i64) -> Result<Value, ApiError> {
        let p = match self.receipts.out.get_mut(&id) {
            None => {
                return Err(ApiError::new(
                    E_INVALID,
                    "only a line that got no receipt can be sent again",
                ))
            }
            Some(p) if p.gave_up_at.is_none() => {
                return Err(ApiError::new(E_INVALID, "still waiting for its receipt"))
            }
            Some(p) => p,
        };
        let Some(tx) = self.ports.get(&p.port).map(|ps| ps.tx.clone()) else {
            return Err(ApiError::new(E_NOT_FOUND, format!("no port {}", p.port)));
        };
        p.sends += 1;
        // One more transmission, then give up again.
        p.max_sends = p.sends;
        p.gave_up_at = None;
        p.deadline = None;
        let (bytes, port, dst, sends) = (p.bytes.clone(), p.port.clone(), p.dst.clone(), p.sends);
        tx.send(PortCmd::Send {
            bytes,
            priority: Priority::Chat,
            token: Some(id),
            link: Some(LinkMode::Ecc),
            receipts: Vec::new(),
        })
        .await
        .map_err(|_| ApiError::new(E_INTERNAL, "port stopped"))?;
        self.log(
            "info",
            Some(&port),
            &format!("chat line {id} to {dst}: sent again by the operator ({sends} in all)"),
        );
        self.republish_chat(id, None);
        Ok(json!({ "requested": true, "sends": sends }))
    }

    /// Receipts owed to `dst` on `port`, taken to ride with a chat line
    /// (`wire`) to that station. Sent on their own now if the line goes
    /// as D-RATS or would be too big to error-correct with them.
    pub(super) async fn receipts_to_ride(
        &mut self,
        port: &str,
        dst: &str,
        wire: &[u8],
    ) -> Vec<u16> {
        let Some(o) = self
            .receipts
            .owed
            .remove(&(port.to_string(), dst.to_string()))
        else {
            return Vec::new();
        };
        let ecc = self
            .ports
            .get(port)
            .is_some_and(|p| p.link_mode == Some(LinkMode::Ecc));
        // The wire form is never shorter than the frame it carries.
        let fits = wire.len() + 3 + 2 * o.seqs.len()
            <= aether_fec::max_frame(&aether_fec::Params::DEFAULT);
        if ecc && fits && o.seqs.len() <= MAX_RECEIPTS {
            o.seqs
        } else {
            self.send_receipts(port, dst, o.seqs).await;
            Vec::new()
        }
    }

    /// Receipt frames to `dst` naming `seqs`: the first in the frame's
    /// `seq`, the rest in its payload (big-endian u16), as many frames as
    /// needed.
    async fn send_receipts(&mut self, port: &str, dst: &str, seqs: Vec<u16>) {
        let me = self.station.callsign.clone();
        for chunk in seqs.chunks(MAX_RECEIPTS) {
            let more: Vec<u8> = chunk[1..].iter().flat_map(|s| s.to_be_bytes()).collect();
            let receipt = Frame::new(chunk[0], session_id::CHAT, chat::RECEIPT, &me, dst, more);
            if let (Some(p), Ok(bytes)) = (
                self.ports.get(port),
                to_wire(&receipt, PayloadEncoding::Never),
            ) {
                let _ =
                    p.tx.send(PortCmd::Send {
                        bytes,
                        priority: Priority::Control,
                        token: None,
                        link: Some(LinkMode::Ecc),
                        receipts: Vec::new(),
                    })
                    .await;
            }
        }
    }

    /// Handle receipt traffic in a received frame. Returns false if the
    /// frame is a resent copy of a chat line already shown (answered again,
    /// not shown again).
    pub(super) async fn receipts_on_frame(&mut self, port: &str, f: &Frame, ecc: bool) -> bool {
        let me = self.station.callsign.clone();
        if f.session != session_id::CHAT || !f.dst.eq_ignore_ascii_case(me.as_bytes()) {
            return true;
        }
        let src = String::from_utf8_lossy(&f.src).to_ascii_uppercase();
        if f.kind == chat::RECEIPT {
            // The frame's `seq`, then any more in its payload.
            let seqs = std::iter::once(f.seq).chain(
                f.payload
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]])),
            );
            for seq in seqs {
                let found = self
                    .receipts
                    .out
                    .iter()
                    .find(|(_, p)| p.seq == seq && p.dst.eq_ignore_ascii_case(&src))
                    .map(|(&id, _)| id);
                let Some(id) = found else { continue };
                let p = self.receipts.out.remove(&id);
                let _ = self.store.set_chat_receipt(id, unix_ms());
                let sends = p.map_or(1, |p| p.sends);
                self.log(
                    "info",
                    Some(port),
                    &format!("chat line {id}: receipt from {src} ({sends} sent)"),
                );
                self.republish_chat(id, None);
            }
            return true;
        }
        if !(ecc && f.kind == chat::TEXT && f.seq != 0) || src.eq_ignore_ascii_case(&me) {
            return true;
        }
        let now = self.now();
        let o = self
            .receipts
            .owed
            .entry((port.to_string(), src.clone()))
            .or_insert(Owed {
                seqs: Vec::new(),
                due: now + RIDE_MS,
            });
        if !o.seqs.contains(&f.seq) {
            o.seqs.push(f.seq);
        }
        self.receipts.seen.insert((src, f.seq), now).is_none()
    }
}
