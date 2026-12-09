//! Messages over text ports (design note 14 §4): an ICS-213 goes out as
//! flmsg's text and ends **Unconfirmed**, since MT63 acknowledges nothing;
//! one that arrives in flmsg's format goes to the Inbox.

use aether_forms::Form;

use super::messages::{summary_json, Via};
use super::*;
use crate::flmsg;

/// The form D-RATS and Aether DV use for ICS-213.
const ICS213: &str = "ICS213_US_OS";

impl Engine {
    pub(super) fn is_text_port(&self, port: &str) -> bool {
        self.ports.get(port).is_some_and(|p| p.kind == "text")
    }

    /// Send message `m` on text port `port` (called by `send_message`).
    pub(super) async fn send_message_text(
        &mut self,
        port: &str,
        m: &aether_store::MessageRow,
    ) -> Result<Value, ApiError> {
        let internal = |e: aether_store::Error| ApiError::new(E_INTERNAL, e.to_string());
        let form = Form::parse(&m.xml).map_err(|e| ApiError::new(E_INVALID, e.to_string()))?;
        if form.id != ICS213 {
            return Err(ApiError::new(
                E_INVALID,
                "only ICS-213 messages go over a text port",
            ));
        }
        let fields: Vec<(String, String)> = form
            .fields
            .iter()
            .map(|f| (f.id.clone(), f.value.clone()))
            .collect();
        let now = unix_ms();
        let out = flmsg::encode_ics213(
            &self.station.callsign,
            &fields,
            now / 1000,
            (now % 1000) as u32 + 1,
        );
        if out.replaced {
            self.log(
                "warn",
                Some(port),
                &format!(
                    "message {}: characters MT63 cannot carry were replaced with plain ones or ?",
                    m.mid
                ),
            );
        }
        let path_kind = self.ports[port].path_kind;
        self.message_state(
            &m.id,
            "sending",
            Some("outbox"),
            Some(&format!(
                "waiting to be sent as text ({} characters)",
                out.text.len()
            )),
            Some(Via::new(port, path_kind, None)),
        );
        self.ports[port]
            .tx
            .send(PortCmd::Text {
                id: m.id.clone(),
                text: out.text,
            })
            .await
            .map_err(|_| ApiError::new(E_INTERNAL, "port stopped"))?;
        self.store
            .message(&m.id)
            .map_err(internal)?
            .map(|m| summary_json(&m))
            .ok_or_else(|| ApiError::new(E_NOT_FOUND, "message vanished"))
    }

    /// A text port finished transmitting message `id`, or gave up.
    pub(super) fn on_text_sent(&mut self, port: &str, id: &str, result: Result<(), String>) {
        let path_kind = self.ports.get(port).map_or("rf_text", |p| p.path_kind);
        match result {
            Ok(()) => self.message_state(
                id,
                "unconfirmed",
                Some("sent"),
                Some("transmitted as text; MT63 has no acknowledgement, so nothing confirms it arrived"),
                Some(Via::new(port, path_kind, None)),
            ),
            Err(e) => self.message_state(
                id,
                "failed",
                None,
                Some(&e),
                Some(Via::new(port, path_kind, None)),
            ),
        }
    }

    /// An flmsg envelope arrived on a text port.
    pub(super) fn on_flmsg(&mut self, port: &str, wrap: Result<flmsg::Wrapped, String>) {
        let w = match wrap {
            Ok(w) => w,
            Err(e) => {
                self.log(
                    "warn",
                    Some(port),
                    &format!("an flmsg message arrived but was not read: {e}"),
                );
                return;
            }
        };
        let Some(m) = flmsg::read_ics213(&w) else {
            let saved = crate::inbox::save_unique(
                &self.files_dir.join("forms"),
                &w.filename,
                w.body.as_bytes(),
            );
            self.log(
                "info",
                Some(port),
                &format!(
                    "an flmsg form that is not an ICS-213 arrived ({}); {}",
                    w.filename,
                    match saved {
                        Ok(p) => format!("saved as {}", p.display()),
                        Err(e) => format!("not saved: {e}"),
                    }
                ),
            );
            return;
        };
        let from = m.from.clone().unwrap_or_else(|| "FLMSG".into());
        let mut form = match Form::from_template(ICS213) {
            Ok(f) => f,
            Err(e) => {
                self.log("error", Some(port), &format!("ICS-213 template: {e}"));
                return;
            }
        };
        for (k, v) in &m.fields {
            let _ = form.set(k, v);
        }
        let me = self.station.callsign.clone();
        form.path.src = Some(from.clone());
        form.path.dst = Some(me);
        // The same envelope heard twice is one message.
        form.path.mid = Some(format!(
            "{from}.fl{}{}",
            flmsg::crc16(w.filename.as_bytes(), false),
            flmsg::crc16(w.body.as_bytes(), false)
        ));
        form.path.hops = vec![from.clone()];
        self.log(
            "info",
            Some(port),
            &format!("flmsg ICS-213 {} from {from}", w.filename),
        );
        self.on_form_received(port, &from, form.to_xml().as_bytes());
    }
}
