//! Communications log (ICS-309): the station's traffic for a period, read
//! from the store, as API rows (`log.entries`) or as a printable HTML form
//! and a CSV file (`log.export`).
//!
//! Rows come from chat lines (text and status; pings, echoes and other
//! frames are left out), messages (from their first send, or when
//! received), file transfers, and, if asked, position reports.
//!
//! Files go in a `Logs` folder beside the received-files folder: by
//! default `Documents/Aether DV/Logs/CALL` (see [`logs_dir`]).

use std::path::{Path, PathBuf};

use super::*;

/// Most rows in one answer or one file; past this, `truncated` is set.
pub const LOG_ROW_LIMIT: usize = 5000;
/// Lines on one printed page of the form.
const ROWS_PER_PAGE: usize = 25;
/// Longest incident name, operator name or preparer kept.
const MAX_FIELD: usize = 120;

/// `log.entries` and `log.export`.
#[derive(Debug)]
pub enum LogCmd {
    Entries(LogQuery),
    Export(LogQuery, Ics309),
}

/// Which traffic to list. `from <= at < to`, Unix milliseconds.
#[derive(Debug, Clone)]
pub struct LogQuery {
    pub from: i64,
    pub to: i64,
    /// One port's traffic only.
    pub port: Option<String>,
    /// Include position reports.
    pub positions: bool,
}

/// What the operator fills in on the form.
#[derive(Debug, Clone, Default)]
pub struct Ics309 {
    pub incident: String,
    /// Free text, such as "Operational period 2". The dates are printed
    /// from the query either way.
    pub operational_period: Option<String>,
    pub operator_name: String,
    pub prepared_by: String,
    /// The operator's time zone, minutes east of UTC: times in the files
    /// are in this zone.
    pub utc_offset_min: i32,
}

/// One row of the log.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub at: i64,
    /// `chat`, `status`, `message`, `file` or `position`
    pub kind: &'static str,
    /// `in` or `out`
    pub direction: &'static str,
    pub from: String,
    pub to: String,
    pub port: Option<String>,
    /// The message id for messages; `None` for the rest.
    pub msg_no: Option<String>,
    pub text: String,
    /// `queued`, `transmitted`, `delivered`, `handed_off`, `received`,
    /// `failed` and the other message and transfer states.
    pub state: Option<String>,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(E_INTERNAL, e.to_string())
}

fn size_words(n: i64) -> String {
    if n >= 1024 {
        format!("{:.1} kB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

fn lat_lon(lat: f64, lon: f64) -> String {
    format!(
        "{:.4} {}, {:.4} {}",
        lat.abs(),
        if lat >= 0.0 { "N" } else { "S" },
        lon.abs(),
        if lon >= 0.0 { "E" } else { "W" }
    )
}

/// Where exported logs go: `.../Received/CALL` (the default received-files
/// folder) gives `.../Logs/CALL`; any other folder gives `Logs` beside it.
pub fn logs_dir(files_dir: &Path, callsign: &str) -> PathBuf {
    let per_station = files_dir.file_name().is_some_and(|n| n == callsign);
    match (per_station, files_dir.parent()) {
        (true, Some(received)) => received.with_file_name("Logs").join(callsign),
        (false, Some(parent)) => parent.join("Logs"),
        (_, None) => files_dir.join("Logs"),
    }
}

/// A file-name part from operator text: no path separators, reserved or
/// control characters, at most 60 characters; "Incident" if nothing is left.
pub fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(60).collect();
    let t = short.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if t.is_empty() {
        "Incident".into()
    } else {
        t.into()
    }
}

/// HTML text: `&`, `<`, `>` and quotes escaped.
pub fn html_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// One CSV field (RFC 4180). Text that a spreadsheet would run as a
/// formula (starting with `=`, `+`, `-`, `@`, tab or CR) gets a leading
/// apostrophe, since chat text comes from other stations.
pub fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// `UTC`, `UTC+01:00`, `UTC-05:00`.
fn zone_label(off: i32) -> String {
    if off == 0 {
        return "UTC".into();
    }
    let a = off.unsigned_abs();
    format!(
        "UTC{}{:02}:{:02}",
        if off < 0 { '-' } else { '+' },
        a / 60,
        a % 60
    )
}

/// (`YYYY-MM-DD`, `HH:MM:SS`) in the zone `off` minutes east of UTC.
fn local(ms: i64, off: i32) -> (String, String) {
    let secs = ms.div_euclid(1000) + i64::from(off) * 60;
    let (y, m, d) = aether_forms::utc_ymd(secs);
    let t = secs.rem_euclid(86_400);
    (
        format!("{y}-{m:02}-{d:02}"),
        format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60),
    )
}

/// A state worth printing next to the text; the usual outcome of each
/// direction (transmitted, received) prints nothing.
fn state_note(state: Option<&str>) -> Option<String> {
    match state? {
        "transmitted" | "received" | "done" => None,
        "handed_off" => Some("handed off".into()),
        "queued" => Some("not sent yet".into()),
        s => Some(s.replace('_', " ")),
    }
}

/// The printable form. `now` is when it is prepared.
pub fn render_html(
    form: &Ics309,
    q: &LogQuery,
    station: &str,
    rows: &[Entry],
    truncated: bool,
    now: i64,
) -> String {
    let off = form.utc_offset_min;
    let e = html_escape;
    let (d_from, t_from) = local(q.from, off);
    let (d_to, t_to) = local(q.to, off);
    let multi_day = d_from != local(q.to - 1, off).0;
    let (d_now, t_now) = local(now, off);
    let zone = zone_label(off);
    let pages: Vec<&[Entry]> = if rows.is_empty() {
        vec![&[]]
    } else {
        rows.chunks(ROWS_PER_PAGE).collect()
    };
    let n_pages = pages.len();
    let period_text = form
        .operational_period
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("<div class=\"v\">{}</div>", e(s)))
        .unwrap_or_default();
    let scope = match &q.port {
        Some(p) => format!("port {}", e(p)),
        None => "all ports".into(),
    };
    let mut o = String::new();
    o.push_str(&format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<title>ICS 309 Communications Log: {}</title>\n<style>\n{CSS}</style>\n</head>\n<body>\n",
        e(&form.incident)
    ));
    for (i, page) in pages.iter().enumerate() {
        o.push_str("<section class=\"page\">\n<table class=\"hdr\">\n");
        o.push_str("<tr><td class=\"title\" colspan=\"2\">COMMUNICATIONS LOG</td><td class=\"form\">ICS 309</td></tr>\n");
        o.push_str(&format!(
            "<tr><td><span class=\"lbl\">1. Incident Name</span><div class=\"v\">{}</div></td>\
<td colspan=\"2\"><span class=\"lbl\">2. Operational Period</span>{period_text}\
<table class=\"op\"><tr><td>Date From: <b>{d_from}</b></td><td>Date To: <b>{d_to}</b></td></tr>\
<tr><td>Time From: <b>{}</b></td><td>Time To: <b>{}</b></td></tr></table></td></tr>\n",
            e(&form.incident),
            &t_from[..5],
            &t_to[..5],
        ));
        o.push_str(&format!(
            "<tr><td><span class=\"lbl\">3. Radio Operator (Name, Call Sign)</span><div class=\"v\">{}{}{}</div></td>\
<td colspan=\"2\"><span class=\"lbl\">Station ID</span><div class=\"v\">{}</div></td></tr>\n</table>\n",
            e(&form.operator_name),
            if form.operator_name.trim().is_empty() { "" } else { ", " },
            e(station),
            e(station),
        ));
        o.push_str(
            "<table class=\"log\">\n<colgroup><col class=\"t\"><col class=\"c\"><col class=\"n\"><col class=\"c\"><col class=\"n\"><col></colgroup>\n<thead>\n<tr><th class=\"sec\" colspan=\"6\">4. Communications Log</th></tr>\n\
<tr><th rowspan=\"2\" class=\"t\">Time</th><th colspan=\"2\">FROM</th><th colspan=\"2\">TO</th><th rowspan=\"2\">Message</th></tr>\n\
<tr><th>Call Sign/ID</th><th>Msg #</th><th>Call Sign/ID</th><th>Msg #</th></tr>\n</thead>\n<tbody>\n",
        );
        for r in page.iter() {
            let (d, t) = local(r.at, off);
            let when = if multi_day {
                format!("{} {}", &d[5..], &t[..5])
            } else {
                t[..5].to_string()
            };
            let note = state_note(r.state.as_deref())
                .map(|n| format!(" <span class=\"st\">({})</span>", e(&n)))
                .unwrap_or_default();
            o.push_str(&format!(
                "<tr><td class=\"t\">{when}</td><td>{}</td><td class=\"n\">{}</td><td>{}</td><td class=\"n\"></td><td class=\"m\">{}{note}</td></tr>\n",
                e(&r.from),
                e(r.msg_no.as_deref().unwrap_or("")),
                e(&r.to),
                e(&r.text),
            ));
        }
        // Blank lines to the end of the page, for traffic written by hand
        // (voice, for one).
        for _ in page.len()..ROWS_PER_PAGE {
            o.push_str("<tr class=\"blank\"><td class=\"t\"></td><td></td><td class=\"n\"></td><td></td><td class=\"n\"></td><td class=\"m\"></td></tr>\n");
        }
        o.push_str("</tbody>\n</table>\n<table class=\"hdr foot\">\n");
        o.push_str(&format!(
            "<tr><td><span class=\"lbl\">5. Prepared By (Name, Call Sign)</span><div class=\"v\">{}</div></td>\
<td><span class=\"lbl\">Date/Time Prepared</span><div class=\"v\">{d_now} {}</div></td>\
<td class=\"pg\"><span class=\"lbl\">Page</span><div class=\"v\">{} of {n_pages}</div></td></tr>\n</table>\n",
            e(&form.prepared_by),
            &t_now[..5],
            i + 1,
        ));
        o.push_str(&format!(
            "<p class=\"src\">Times are {zone}. Made by Aether DV {} from the station's record of traffic on {scope}.{}</p>\n</section>\n",
            crate::station::VERSION,
            if truncated && i + 1 == n_pages {
                format!(" Only the first {LOG_ROW_LIMIT} entries of the period are listed.")
            } else {
                String::new()
            },
        ));
    }
    o.push_str("</body>\n</html>\n");
    o
}

const CSS: &str =
    "body { font: 10pt Arial, Helvetica, sans-serif; color: #000; background: #fff; margin: 0; }
.page { max-width: 7.5in; margin: 0.4in auto; }
table { border-collapse: collapse; width: 100%; }
.hdr td { border: 1px solid #000; vertical-align: top; padding: 3px 5px; }
.hdr .title { font-size: 13pt; font-weight: bold; text-align: center; }
.hdr .form { font-weight: bold; text-align: center; white-space: nowrap; width: 1%; }
.lbl { display: block; font-size: 7.5pt; font-weight: bold; }
.v { min-height: 1.2em; }
.op td { border: 0; padding: 1px 8px 1px 0; }
.log th, .log td { border: 1px solid #000; padding: 2px 4px; vertical-align: top; }
.log th { font-size: 8pt; }
.log th.sec { text-align: left; }
.log td.n { font-size: 7.5pt; overflow-wrap: anywhere; }
.log { table-layout: fixed; }
.log col.t { width: 8%; }
.log col.c { width: 10%; }
.log col.n { width: 12%; }
.log td.m { white-space: pre-wrap; overflow-wrap: anywhere; }
.log tr.blank td { height: 1.25em; }
.log tr { break-inside: avoid; }
.st { font-size: 8pt; }
.foot td { border-top: 0; }
.foot .pg { white-space: nowrap; width: 1%; }
.src { font-size: 7.5pt; margin: 3px 0 0; }
@page { margin: 0.4in; }
@media print {
  .page { margin: 0; max-width: none; }
  .page + .page { break-before: page; }
}
";

/// The same rows as CSV, with a header line; CRLF line ends and a UTF-8
/// byte order mark, so spreadsheets read accents correctly.
pub fn render_csv(rows: &[Entry], utc_offset_min: i32) -> String {
    let mut o = String::from("\u{feff}");
    let head = [
        "Date".to_string(),
        format!("Time ({})", zone_label(utc_offset_min)),
        "Direction".into(),
        "Kind".into(),
        "From".into(),
        "To".into(),
        "Msg #".into(),
        "Message".into(),
        "State".into(),
        "Port".into(),
    ];
    o.push_str(
        &head
            .iter()
            .map(|h| csv_field(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    o.push_str("\r\n");
    for r in rows {
        let (d, t) = local(r.at, utc_offset_min);
        let fields = [
            d.as_str(),
            t.as_str(),
            r.direction,
            r.kind,
            &r.from,
            &r.to,
            r.msg_no.as_deref().unwrap_or(""),
            &r.text,
            r.state.as_deref().unwrap_or(""),
            r.port.as_deref().unwrap_or(""),
        ];
        o.push_str(
            &fields
                .iter()
                .map(|f| csv_field(f))
                .collect::<Vec<_>>()
                .join(","),
        );
        o.push_str("\r\n");
    }
    o
}

/// The first `ICS-309 <incident> <date time>[ (n)]` with neither file present.
fn free_stem(dir: &Path, base: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let stem = if n == 1 {
            base.to_string()
        } else {
            format!("{base} ({n})")
        };
        let p = dir.join(&stem);
        if !p.with_extension("html").exists() && !p.with_extension("csv").exists() {
            return p;
        }
        n += 1;
    }
}

fn clean_field(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_FIELD)
        .collect()
}

impl Engine {
    pub(super) fn on_log_cmd(&mut self, c: LogCmd) -> Result<Value, ApiError> {
        match c {
            LogCmd::Entries(q) => {
                let (rows, truncated) = self.log_entries(&q)?;
                Ok(json!({ "rows": rows, "truncated": truncated, "limit": LOG_ROW_LIMIT }))
            }
            LogCmd::Export(q, form) => self.log_export(&q, form),
        }
    }

    /// The period's traffic, oldest first, and whether rows were left out.
    pub(super) fn log_entries(&self, q: &LogQuery) -> Result<(Vec<Entry>, bool), ApiError> {
        if q.to <= q.from {
            return Err(ApiError::new(
                E_INVALID,
                "the period must end after it starts",
            ));
        }
        let me = self.station.callsign.as_str();
        let port = q.port.as_deref();
        let lim = (LOG_ROW_LIMIT + 1) as u32;
        let mut out = Vec::new();
        for c in self
            .store
            .log_chat(q.from, q.to, port, &["text", "status"], lim)
            .map_err(internal)?
        {
            let incoming = c.direction == Direction::In;
            let status = c.kind == "status";
            out.push(Entry {
                at: c.at,
                kind: if status { "status" } else { "chat" },
                direction: if incoming { "in" } else { "out" },
                from: c.src,
                to: c.dst,
                port: c.port_id,
                msg_no: None,
                text: if status {
                    format!("Status: {}", c.body)
                } else {
                    c.body
                },
                state: Some(if incoming {
                    "received".into()
                } else if c.receipt_at.is_some() {
                    "delivered".into()
                } else {
                    c.tx_state.unwrap_or_else(|| "queued".into())
                }),
            });
        }
        for m in self
            .store
            .log_messages(q.from, q.to, port, lim)
            .map_err(internal)?
        {
            let incoming = m.message.state == "received";
            // A message this station relayed for another.
            let relayed = !incoming && !m.message.src.eq_ignore_ascii_case(me);
            let subject = m
                .message
                .subject
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "(no subject)".into());
            out.push(Entry {
                at: m.at,
                kind: "message",
                direction: if incoming { "in" } else { "out" },
                from: m.message.src,
                to: super::relay::describe_dst(&m.message.dst),
                port: m.port_id,
                msg_no: Some(m.message.mid),
                text: if relayed {
                    format!("Relayed: {subject}")
                } else {
                    subject
                },
                state: Some(m.message.state),
            });
        }
        for t in self
            .store
            .log_files(q.from, q.to, port, lim)
            .map_err(internal)?
        {
            let send = t.direction == "send";
            let size = size_words(t.total_bytes);
            out.push(Entry {
                at: t.created_at,
                kind: "file",
                direction: if send { "out" } else { "in" },
                from: if send { me.to_string() } else { t.peer.clone() },
                to: if send { t.peer } else { me.to_string() },
                port: t.port_id,
                msg_no: None,
                text: if t.protocol == "legacy_file" {
                    format!("File {} ({size} compressed)", t.filename)
                } else {
                    format!("File {} ({size})", t.filename)
                },
                state: Some(match t.state.as_str() {
                    "done" if send && t.receipt_at.is_some() => "delivered".into(),
                    "done" if send => "handed_off".into(),
                    "done" => "received".into(),
                    s => s.into(),
                }),
            });
        }
        if q.positions {
            for p in self
                .store
                .log_positions(q.from, q.to, port, lim)
                .map_err(internal)?
            {
                let mine = p.callsign.eq_ignore_ascii_case(me);
                let mut text = format!("Position {}", lat_lon(p.lat, p.lon));
                if let Some(c) = p.comment.as_deref().filter(|c| !c.trim().is_empty()) {
                    text.push_str(": ");
                    text.push_str(c);
                }
                out.push(Entry {
                    at: p.received_at,
                    kind: "position",
                    direction: if mine { "out" } else { "in" },
                    from: p.callsign,
                    to: aether_ddt2::session::CQCQCQ.into(),
                    port: p.port_id,
                    msg_no: None,
                    text,
                    state: Some(if mine { "transmitted" } else { "received" }.into()),
                });
            }
        }
        // Stable: rows of one time keep their table order.
        out.sort_by_key(|e| e.at);
        let truncated = out.len() > LOG_ROW_LIMIT;
        out.truncate(LOG_ROW_LIMIT);
        Ok((out, truncated))
    }

    fn log_export(&mut self, q: &LogQuery, mut form: Ics309) -> Result<Value, ApiError> {
        form.incident = clean_field(&form.incident);
        form.operator_name = clean_field(&form.operator_name);
        form.prepared_by = clean_field(&form.prepared_by);
        form.operational_period = form.operational_period.as_deref().map(clean_field);
        form.utc_offset_min = form.utc_offset_min.clamp(-14 * 60, 14 * 60);
        if form.incident.is_empty() {
            return Err(ApiError::new(E_INVALID, "enter the incident name"));
        }
        let (rows, truncated) = self.log_entries(q)?;
        let now = unix_ms();
        let station = self.station.callsign.clone();
        let html = render_html(&form, q, &station, &rows, truncated, now);
        let csv = render_csv(&rows, form.utc_offset_min);
        let dir = logs_dir(&self.files_dir, &station);
        std::fs::create_dir_all(&dir)
            .map_err(|e| internal(format!("cannot create {}: {e}", dir.display())))?;
        let (d, t) = local(now, form.utc_offset_min);
        let base = format!(
            "ICS-309 {} {d} {}{}",
            safe_name(&form.incident),
            &t[..2],
            &t[3..5]
        );
        let stem = free_stem(&dir, &base);
        // `with_extension` would cut an incident name with a dot in it.
        let html_path = PathBuf::from(format!("{}.html", stem.display()));
        let csv_path = PathBuf::from(format!("{}.csv", stem.display()));
        for (p, data) in [(&html_path, &html), (&csv_path, &csv)] {
            std::fs::write(p, data)
                .map_err(|e| internal(format!("cannot write {}: {e}", p.display())))?;
        }
        self.log(
            "info",
            None,
            &format!(
                "ICS-309 log saved with {} entries: {}",
                rows.len(),
                html_path.display()
            ),
        );
        Ok(json!({
            "html": html_path, "csv": csv_path, "rows": rows.len(),
            "truncated": truncated, "dir": dir,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(safe_name("Flood/Response: day 2"), "Flood Response day 2");
        assert_eq!(safe_name("..\\..\\etc"), "etc");
        assert_eq!(safe_name("  \n\t "), "Incident");
        assert_eq!(safe_name("a<b>c|d?e*f\"g"), "a b c d e f g");
        assert_eq!(safe_name(&"x".repeat(100)).len(), 60);
    }

    #[test]
    fn csv_fields_are_quoted_and_formulas_disarmed() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("two\nlines"), "\"two\nlines\"");
        assert_eq!(csv_field("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(csv_field("-5 dB, weak"), "\"'-5 dB, weak\"");
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(
            html_escape("<b>&\"'</b>"),
            "&lt;b&gt;&amp;&quot;&#39;&lt;/b&gt;"
        );
    }

    #[test]
    fn logs_go_beside_the_received_files() {
        assert_eq!(
            logs_dir(Path::new("/d/Aether DV/Received/KK4ODA"), "KK4ODA"),
            Path::new("/d/Aether DV/Logs/KK4ODA")
        );
        assert_eq!(
            logs_dir(Path::new("/srv/radio/inbox"), "KK4ODA"),
            Path::new("/srv/radio/Logs")
        );
    }

    #[test]
    fn times_use_the_given_zone() {
        // 2026-12-09 03:30:00 UTC
        let ms = 1_796_787_000_000;
        assert_eq!(local(ms, 0), ("2026-12-09".into(), "03:30:00".into()));
        assert_eq!(local(ms, -300), ("2026-12-08".into(), "22:30:00".into()));
        assert_eq!(zone_label(-300), "UTC-05:00");
        assert_eq!(zone_label(330), "UTC+05:30");
    }

    #[test]
    fn pages_hold_a_fixed_number_of_lines() {
        let row = |i: i64| Entry {
            at: 1_796_787_000_000 + i * 60_000,
            kind: "chat",
            direction: "in",
            from: "W4DRS".into(),
            to: "CQCQCQ".into(),
            port: Some("net".into()),
            msg_no: None,
            text: format!("line {i}"),
            state: Some("received".into()),
        };
        let rows: Vec<Entry> = (0..30).map(row).collect();
        let q = LogQuery {
            from: 1_796_774_400_000,
            to: 1_796_860_800_000,
            port: None,
            positions: false,
        };
        let form = Ics309 {
            incident: "Drill".into(),
            ..Ics309::default()
        };
        let html = render_html(&form, &q, "KK4ODA", &rows, false, q.from);
        assert_eq!(html.matches("<section class=\"page\">").count(), 2);
        assert!(html.contains("1 of 2") && html.contains("2 of 2"));
        assert_eq!(
            html.matches("<tr class=\"blank\">").count(),
            2 * ROWS_PER_PAGE - 30
        );
    }
}
