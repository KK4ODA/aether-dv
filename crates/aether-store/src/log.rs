//! Read-only queries for the traffic log (ICS-309). Each returns the rows
//! of one table between two times, oldest first, at most `limit` of them;
//! the engine merges them in time order.

use rusqlite::params;

use crate::{
    chat_row, message_row, transfer_from_row, ChatLine, MessageRow, PositionRow, Result, Store,
    TransferRow, MESSAGE_COLS, TRANSFER_COLS,
};

/// A message with the time it entered the traffic record: when it was
/// first queued to send, or when it was received. Drafts never sent have
/// no such time and are not listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedMessage {
    pub message: MessageRow,
    pub at: i64,
    /// The port of its latest event that names one.
    pub port_id: Option<String>,
}

impl Store {
    /// Chat lines of the kinds in `kinds` with `from <= at < to`.
    pub fn log_chat(
        &self,
        from: i64,
        to: i64,
        port_id: Option<&str>,
        kinds: &[&str],
        limit: u32,
    ) -> Result<Vec<ChatLine>> {
        let kinds = kinds.join(",");
        let mut st = self.conn.prepare(
            "SELECT id,port_id,direction,src,dst,kind,body,at,tx_state,frame_crc,receipt_at FROM chat_lines
             WHERE at >= ?1 AND at < ?2 AND (?3 IS NULL OR port_id = ?3)
               AND instr(',' || ?4 || ',', ',' || kind || ',') > 0
             ORDER BY at, id LIMIT ?5",
        )?;
        let rows = st.query_map(params![from, to, port_id, kinds, limit], chat_row)?;
        rows.collect()
    }

    /// Messages sent or received with `from <= at < to` (see [`LoggedMessage`]).
    pub fn log_messages(
        &self,
        from: i64,
        to: i64,
        port_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<LoggedMessage>> {
        let cols = MESSAGE_COLS
            .split(',')
            .map(|c| format!("m.{c}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut st = self.conn.prepare(&format!(
            "SELECT * FROM (
                SELECT {cols},
                  (SELECT min(e.at) FROM message_events e WHERE e.message_id = m.id AND e.state <> 'draft') AS log_at,
                  (SELECT e.port_id FROM message_events e WHERE e.message_id = m.id AND e.port_id IS NOT NULL
                     ORDER BY e.id DESC LIMIT 1) AS log_port
                FROM messages m)
             WHERE log_at IS NOT NULL AND log_at >= ?1 AND log_at < ?2 AND (?3 IS NULL OR log_port = ?3)
             ORDER BY log_at, id LIMIT ?4"
        ))?;
        let rows = st.query_map(params![from, to, port_id, limit], |r| {
            Ok(LoggedMessage {
                message: message_row(r)?,
                at: r.get(14)?,
                port_id: r.get(15)?,
            })
        })?;
        rows.collect()
    }

    /// File transfers (not the form transfers that carry messages) started
    /// with `from <= created_at < to`.
    pub fn log_files(
        &self,
        from: i64,
        to: i64,
        port_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<TransferRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {TRANSFER_COLS} FROM transfers
             WHERE created_at >= ?1 AND created_at < ?2 AND (?3 IS NULL OR port_id = ?3)
               AND protocol <> 'legacy_form' AND message_id IS NULL
             ORDER BY created_at, id LIMIT ?4"
        ))?;
        let rows = st.query_map(params![from, to, port_id, limit], transfer_from_row)?;
        rows.collect()
    }

    /// Position reports, sent and received, with `from <= received_at < to`.
    pub fn log_positions(
        &self,
        from: i64,
        to: i64,
        port_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<PositionRow>> {
        let mut st = self.conn.prepare(
            "SELECT callsign,port_id,received_at,fix_time,lat,lon,alt_m,course,speed_kmh,symbol,comment,source_fmt,raw
             FROM positions WHERE received_at >= ?1 AND received_at < ?2 AND (?3 IS NULL OR port_id = ?3)
             ORDER BY received_at, id LIMIT ?4",
        )?;
        let rows = st.query_map(params![from, to, port_id, limit], |r| {
            Ok(PositionRow {
                callsign: r.get(0)?,
                port_id: r.get(1)?,
                received_at: r.get(2)?,
                fix_time: r.get(3)?,
                lat: r.get(4)?,
                lon: r.get(5)?,
                alt_m: r.get(6)?,
                course: r.get(7)?,
                speed_kmh: r.get(8)?,
                symbol: r.get(9)?,
                comment: r.get(10)?,
                source_fmt: r.get(11)?,
                raw: r.get(12)?,
            })
        })?;
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    fn chat(at: i64, kind: &str, port: &str, body: &str) -> ChatLine {
        ChatLine {
            id: 0,
            port_id: Some(port.into()),
            direction: Direction::In,
            src: "W4DRS".into(),
            dst: "CQCQCQ".into(),
            kind: kind.into(),
            body: body.into(),
            at,
            tx_state: None,
            frame_crc: None,
            receipt_at: None,
        }
    }

    fn store() -> Store {
        let s = Store::open(None).unwrap();
        for id in ["net", "rf"] {
            s.upsert_port(
                &PortRow {
                    id: id.into(),
                    kind: "ratflector".into(),
                    name: id.into(),
                    enabled: true,
                    profile_id: None,
                    device_ident: None,
                    config_json: "{}".into(),
                    mode_policy: "slow".into(),
                },
                1,
            )
            .unwrap();
        }
        s
    }

    #[test]
    fn chat_is_filtered_by_time_port_and_kind() {
        let s = store();
        s.insert_chat(&chat(100, "text", "net", "a")).unwrap();
        s.insert_chat(&chat(200, "ping_req", "net", "ping"))
            .unwrap();
        s.insert_chat(&chat(300, "text", "rf", "b")).unwrap();
        s.insert_chat(&chat(400, "text", "net", "c")).unwrap();
        let all = s.log_chat(100, 400, None, &["text"], 10).unwrap();
        assert_eq!(
            all.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        let net = s.log_chat(0, 1000, Some("net"), &["text"], 10).unwrap();
        assert_eq!(net.len(), 2);
        let one = s.log_chat(0, 1000, None, &["text", "ping_req"], 1).unwrap();
        assert_eq!(one[0].body, "a");
    }

    #[test]
    fn messages_are_listed_from_their_first_send_and_drafts_are_not() {
        let s = store();
        let msg = |id: &str, state: &str| MessageRow {
            id: id.into(),
            mid: format!("KK4ODA.{id}"),
            folder: "outbox".into(),
            form_id: None,
            subject: Some(format!("subject {id}")),
            src: "KK4ODA".into(),
            dst: "W4DRS".into(),
            priority: "routine".into(),
            xml: "<form/>".into(),
            state: state.into(),
            state_reason: None,
            attempts: 0,
            created_at: 50,
            updated_at: 50,
        };
        let ev = |at: i64, state: &str, port: Option<&str>| MessageEvent {
            at,
            state: state.into(),
            port_id: port.map(Into::into),
            ..MessageEvent::default()
        };
        s.insert_message(&msg("d", "draft"), &ev(50, "draft", None))
            .unwrap();
        s.insert_message(&msg("s", "draft"), &ev(50, "draft", None))
            .unwrap();
        s.set_message_state("s", None, None, false, &ev(150, "queued", Some("net")))
            .unwrap();
        s.set_message_state("s", None, None, true, &ev(160, "sending", Some("rf")))
            .unwrap();
        let got = s.log_messages(0, 1000, None, 10).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].message.id, "s");
        assert_eq!(got[0].at, 150);
        assert_eq!(got[0].port_id.as_deref(), Some("rf"));
        assert!(s.log_messages(0, 150, None, 10).unwrap().is_empty());
        assert!(s.log_messages(0, 1000, Some("net"), 10).unwrap().is_empty());
    }
}
