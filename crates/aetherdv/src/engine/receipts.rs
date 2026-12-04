//! Receipts for chat lines between Aether DV stations (ADR-0011).
//!
//! A chat line to one station, sent error-corrected (ADR-0010), carries a
//! non-zero DDT2 `seq`. Only Aether DV reads error-corrected frames, so the
//! addressee is Aether DV: it answers with a `chat::RECEIPT` frame (also
//! error-corrected) naming that `seq`, and shows a resent line only once.
//! Without a receipt the sender sends the line again, up to [`MAX_SENDS`]
//! times in all. D-RATS chat and broadcast chat stay as they were.

use super::*;
use aether_ddt2::session::{chat, id as session_id, CQCQCQ};

/// Most transmissions of one line: the first and three resends.
pub(super) const MAX_SENDS: u32 = 4;
/// A receipt that arrives after we gave up still counts, this long.
const LATE_MS: u64 = 600_000;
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
}

impl Receipts {
    pub(super) fn new(wait_s: u64) -> Receipts {
        Receipts {
            wait_ms: wait_s * 1000,
            out: HashMap::new(),
            seen: HashMap::new(),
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
                .is_some_and(|p| p.link_mode == Some(LinkMode::Ecc))
    }

    pub(super) fn expect_receipt(
        &mut self,
        id: i64,
        port: &str,
        dst: &str,
        seq: u16,
        bytes: Vec<u8>,
    ) {
        self.receipts.out.insert(
            id,
            Pending {
                port: port.into(),
                dst: dst.into(),
                seq,
                bytes,
                sends: 1,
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
            let (port, dst, sends) = (p.port.clone(), p.dst.clone(), p.sends);
            if sends >= MAX_SENDS {
                p.deadline = None;
                p.gave_up_at = Some(now);
                self.log(
                    "warn",
                    Some(&port),
                    &format!("chat line {id} to {dst}: no receipt after {sends} transmissions"),
                );
            } else {
                p.sends += 1;
                p.deadline = None;
                let bytes = p.bytes.clone();
                self.log(
                    "info",
                    Some(&port),
                    &format!(
                        "chat line {id} to {dst}: no receipt, sending again ({} of {MAX_SENDS})",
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
                        })
                        .await;
                }
            }
            self.republish_chat(id, None);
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
            let found = self
                .receipts
                .out
                .iter()
                .find(|(_, p)| p.seq == f.seq && p.dst.eq_ignore_ascii_case(&src))
                .map(|(&id, _)| id);
            if let Some(id) = found {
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
        let receipt = Frame::new(
            f.seq,
            session_id::CHAT,
            chat::RECEIPT,
            &me,
            &src,
            Vec::new(),
        );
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
                })
                .await;
        }
        let now = self.now();
        self.receipts.seen.insert((src, f.seq), now).is_none()
    }
}
