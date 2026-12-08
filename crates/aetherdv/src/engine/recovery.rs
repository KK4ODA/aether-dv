//! Picking up after a restart. The engine may have been killed, crashed or
//! lost power with work accepted but not finished; the database says what.
//!
//! * Chat lines still `queued` had not been handed to a radio. Lines under
//!   an hour old are sent now; older ones are marked failed, since a chat
//!   line that old would arrive out of the conversation.
//! * Messages `queued` or `sending` are sent again. A receiver keeps one
//!   copy per message id, so a repeat is harmless (at least once).
//! * Unfinished transfers end as failed: their block state lived in memory.
//!
//! Only rows written before this run started are touched.

use super::*;

/// A chat line queued longer ago than this is not sent after a restart.
const CHAT_STALE_MS: i64 = 3_600_000;
/// Ports get this long to open before queued work is handed to them.
const SETTLE_MS: u64 = 2_000;
const STOPPED_TRANSFER: &str = "interrupted: the engine stopped during the transfer";

pub(super) struct Recovery {
    chat: Vec<ChatLine>,
    /// Message id, and the port it was last sent on.
    messages: Vec<(String, Option<String>)>,
}

impl Engine {
    /// At start, before any command is taken.
    pub(super) fn recovery_at_start(&mut self) {
        let now = unix_ms();
        let unfinished = match self.store.transfers(false, 100_000) {
            Ok(v) => v,
            Err(e) => {
                self.log("error", None, &format!("unfinished transfers: {e}"));
                Vec::new()
            }
        };
        for t in unfinished {
            if self
                .store
                .fail_transfer(&t.id, STOPPED_TRANSFER, now)
                .unwrap_or(false)
            {
                let dir = if t.direction == "send" { "to" } else { "from" };
                self.log(
                    "warn",
                    t.port_id.as_deref(),
                    &format!(
                        "transfer of {} {dir} {} ended at {} of {} bytes: the engine stopped during it",
                        t.filename, t.peer, t.done_bytes, t.total_bytes
                    ),
                );
            }
        }
        let chat = self.store.chat_unsent().unwrap_or_default();
        let messages = self
            .store
            .messages_in_flight()
            .unwrap_or_default()
            .into_iter()
            .map(|m| {
                let port = self
                    .store
                    .message_events(&m.id)
                    .unwrap_or_default()
                    .into_iter()
                    .rev()
                    .find_map(|e| e.port_id);
                (m.id, port)
            })
            .collect::<Vec<_>>();
        if !chat.is_empty() || !messages.is_empty() {
            self.recovery = Some(Recovery { chat, messages });
        }
    }

    /// Once the ports have had time to open: send what was left.
    pub(super) async fn recovery_tick(&mut self) {
        if self.recovery.is_none() || self.now() < SETTLE_MS {
            return;
        }
        let Some(r) = self.recovery.take() else {
            return;
        };
        let now = unix_ms();
        for line in r.chat {
            let port = line.port_id.clone().unwrap_or_default();
            let why_not = if line.kind != "text" {
                Some("not sent: the engine stopped before sending it".to_string())
            } else if !self.ports.contains_key(&port) {
                Some(format!(
                    "not sent: the engine stopped before sending it, and port {port} no longer exists"
                ))
            } else if now - line.at > CHAT_STALE_MS {
                Some("not sent: the engine stopped before sending it, over an hour ago".to_string())
            } else {
                None
            };
            if let Some(reason) = why_not {
                self.chat_state(line.id, "failed", Some(reason));
                continue;
            }
            let (frame, enc) = self.station.chat_frame(&line.dst, &line.body);
            self.log(
                "info",
                Some(&port),
                &format!(
                    "sending chat line {} to {}, queued before the engine stopped",
                    line.id, line.dst
                ),
            );
            if let Err(e) = self.chat_dispatch(&port, &line, frame, enc).await {
                self.chat_state(line.id, "failed", Some(e.message));
            }
        }
        for (id, port) in r.messages {
            self.message_state(
                &id,
                "failed",
                None,
                Some("the engine stopped while the message was queued or being sent"),
                None,
            );
            let port = port.filter(|p| self.ports.contains_key(p));
            if let Err(e) = self.send_message(&id, port).await {
                self.log(
                    "warn",
                    None,
                    &format!(
                        "message {id} was being sent when the engine stopped; not sent again: {}",
                        e.message
                    ),
                );
            }
        }
    }
}
