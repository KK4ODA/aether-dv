//! Text port (design note 14 §4): chat lines and ICS-213 messages as text,
//! in MT63, through fldigi or through an RPMI modem's broadcasts. The
//! flmsg format is Aether DV's own code (`crate::flmsg`), so no flmsg runs
//! here. Nothing on this port is acknowledged: a message is transmitted,
//! never handed off or delivered.

use std::collections::VecDeque;

use ::rpmi::host::Event as RpmiEvent;
use base64::Engine as _;

use super::*;
use crate::flmsg::{self, Found, Scanner};

/// How the port reaches its modem.
#[derive(Debug, Clone, PartialEq)]
pub enum TextModem {
    /// fldigi's XML-RPC interface (`host:port`, 7362 by default).
    Fldigi { address: String, mode: String },
    /// An RPMI adapter whose modem carries broadcasts.
    Rpmi { address: String },
}

impl TextModem {
    pub fn from_config(
        modem: &str,
        address: Option<&str>,
        mode: &str,
    ) -> Result<TextModem, String> {
        if ![
            "MT63-2KL",
            "MT63-1KS",
            "MT63-2KS",
            "MT63-1KL",
            "MT63-500S",
            "MT63-500L",
        ]
        .contains(&mode)
        {
            return Err(format!(
                "mode must be one of fldigi's MT63 modes, such as MT63-2KL, not {mode}"
            ));
        }
        Ok(match modem {
            "fldigi" => TextModem::Fldigi {
                address: address.unwrap_or("127.0.0.1:7362").to_string(),
                mode: mode.to_string(),
            },
            "rpmi" => TextModem::Rpmi {
                address: address
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("127.0.0.1:{}", ::rpmi::DEFAULT_PORT)),
            },
            other => return Err(format!("modem must be fldigi or rpmi, not {other}")),
        })
    }

    fn describe(&self) -> String {
        match self {
            TextModem::Fldigi { address, mode } => format!("fldigi at {address}, {mode}"),
            TextModem::Rpmi { address } => format!("RPMI adapter at {address}"),
        }
    }
}

pub struct TextParams {
    pub tap: Tap,
    pub name: String,
    pub callsign: String,
    pub modem: TextModem,
    pub app: String,
}

/// What waits to go out: a chat line (engine token) or a message (id).
enum Out {
    Chat(i64),
    Message(String),
}

struct Pending {
    who: Option<Out>,
    text: String,
}

/// A chat line as it goes on the air: `CQ DE KK4ODA: text`, or the
/// station's call sign in place of CQ.
pub fn chat_text(src: &str, dst: &str, body: &str) -> String {
    let to = if dst.eq_ignore_ascii_case(aether_ddt2::session::CQCQCQ) {
        "CQ"
    } else {
        dst
    };
    format!(
        "{to} DE {src}: {}\n",
        flmsg::ascii(body).0.replace('\n', " ")
    )
}

/// A received line, as (from, to, text) when it has that form.
pub fn read_chat(line: &str) -> (Option<String>, Option<String>, String) {
    if let Some((head, body)) = line.split_once(": ") {
        let words: Vec<&str> = head.split_whitespace().collect();
        if let [to, de, from] = words[..] {
            if de.eq_ignore_ascii_case("DE") && is_call(from) {
                let to = if to.eq_ignore_ascii_case("CQ") {
                    aether_ddt2::session::CQCQCQ.to_string()
                } else {
                    to.to_ascii_uppercase()
                };
                return (Some(from.to_ascii_uppercase()), Some(to), body.to_string());
            }
        }
    }
    (None, None, line.to_string())
}

fn is_call(s: &str) -> bool {
    (3..=8).contains(&s.len())
        && s.chars().any(|c| c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '/')
}

// ---- fldigi over XML-RPC -----------------------------------------------------

/// An XML-RPC parameter.
pub enum Param<'a> {
    Str(&'a str),
}

/// A value fldigi answered with.
#[derive(Debug, Clone, PartialEq)]
pub enum Xv {
    Text(String),
    Bytes(Vec<u8>),
}

impl Xv {
    fn text(&self) -> String {
        match self {
            Xv::Text(t) => t.clone(),
            Xv::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        }
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let ent = &rest[1..end];
        let c = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The body of an XML-RPC call.
pub fn xmlrpc_request(method: &str, params: &[Param]) -> String {
    let mut b =
        format!("<?xml version=\"1.0\"?><methodCall><methodName>{method}</methodName><params>");
    for p in params {
        match p {
            Param::Str(s) => b.push_str(&format!(
                "<param><value><string>{}</string></value></param>",
                xml_escape(s)
            )),
        }
    }
    b.push_str("</params></methodCall>");
    b
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let a = s.find(open)? + open.len();
    let b = s[a..].find(close)? + a;
    Some(&s[a..b])
}

/// The value an XML-RPC response holds, or the fault's text.
pub fn xmlrpc_value(body: &str) -> Result<Xv, String> {
    if body.contains("<fault>") {
        let text = between(body, "<name>faultString</name>", "</member>")
            .and_then(|m| between(m, "<value>", "</value>"))
            .map(|v| xml_unescape(v.replace("<string>", "").replace("</string>", "").trim()))
            .unwrap_or_else(|| "fldigi answered with a fault".into());
        return Err(text);
    }
    let params = between(body, "<params>", "</params>").unwrap_or("");
    let Some(v) = between(params, "<value>", "</value>") else {
        return Ok(Xv::Text(String::new()));
    };
    let v = v.trim();
    if let Some(b) = between(v, "<base64>", "</base64>") {
        let clean: String = b.chars().filter(|c| !c.is_whitespace()).collect();
        return base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map(Xv::Bytes)
            .map_err(|e| format!("fldigi sent bad base64: {e}"));
    }
    if v == "<base64/>" || v == "<string/>" {
        return Ok(Xv::Text(String::new()));
    }
    for tag in ["string", "i4", "int", "double", "boolean"] {
        if let Some(t) = between(v, &format!("<{tag}>"), &format!("</{tag}>")) {
            return Ok(Xv::Text(xml_unescape(t)));
        }
    }
    Ok(Xv::Text(xml_unescape(v)))
}

/// One XML-RPC call to fldigi at `addr`, on a connection of its own.
async fn call(addr: &str, method: &str, params: &[Param<'_>]) -> Result<Xv, String> {
    let body = xmlrpc_request(method, params);
    let req = format!(
        "POST /RPC2 HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: Aether DV\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let go = async {
        let mut s = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
        s.write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut resp = Vec::new();
        let mut buf = vec![0u8; 8192];
        loop {
            let n = s.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            resp.extend(&buf[..n]);
            // Stop at Content-Length, if the server keeps the connection.
            if let Some(h) = resp.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&resp[..h]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok());
                if len.is_some_and(|l| resp.len() >= h + 4 + l) {
                    break;
                }
            }
        }
        let h = resp
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or("fldigi's answer had no body")?;
        let head = String::from_utf8_lossy(&resp[..h]).to_string();
        if !head.starts_with("HTTP/1.")
            || !head.split_whitespace().nth(1).is_some_and(|c| c == "200")
        {
            return Err(format!(
                "fldigi answered {}",
                head.lines().next().unwrap_or("nothing")
            ));
        }
        xmlrpc_value(&String::from_utf8_lossy(&resp[h + 4..]))
    };
    tokio::time::timeout(Duration::from_secs(10), go)
        .await
        .map_err(|_| format!("{method}: fldigi did not answer"))?
        .map_err(|e| format!("{method}: {e}"))
}

/// Estimated time on the air, for the give-up deadline (derived from
/// fldigi's constants, `fldigi-flmsg.md` §2).
fn air_ms(mode: &str, chars: usize) -> u64 {
    let cps = if mode.starts_with("MT63-2K") {
        20
    } else if mode.starts_with("MT63-1K") {
        10
    } else {
        5
    };
    11_000 + (chars as u64 * 1000) / cps
}

// ---- the port -----------------------------------------------------------------

fn sent(p: &TextParams, who: Option<Out>, result: Result<(), String>) -> Option<PortEvt> {
    Some(match (who?, result) {
        (Out::Chat(t), Ok(())) => PortEvt::Transmitted {
            port: p.name.clone(),
            token: t,
        },
        (Out::Chat(t), Err(reason)) => PortEvt::NotTransmitted {
            port: p.name.clone(),
            token: t,
            reason,
        },
        (Out::Message(id), result) => PortEvt::TextSent {
            port: p.name.clone(),
            id,
            result,
        },
    })
}

/// Turn found text into port events.
fn found_events(p: &TextParams, found: Vec<Found>) -> Vec<PortEvt> {
    found
        .into_iter()
        .map(|f| match f {
            Found::Line(line) => {
                let (from, to, body) = read_chat(&line);
                PortEvt::TextIn {
                    port: p.name.clone(),
                    from,
                    to,
                    body,
                }
            }
            Found::Wrap(w) => PortEvt::FlmsgIn {
                port: p.name.clone(),
                wrap: w,
            },
        })
        .collect()
}

/// What became of a send from the engine.
enum FromSend {
    Go(Pending),
    /// It cannot go on a text port; the event says so, if it had a token.
    Refused(Option<PortEvt>),
}

/// A send from the engine: chat lines become text; other frames cannot go.
fn from_send(p: &TextParams, bytes: &[u8], token: Option<i64>) -> FromSend {
    let mut d = Deframer::default();
    let mut ev = Vec::new();
    d.feed(bytes, &mut ev);
    let frame = ev.into_iter().find_map(|e| match e {
        Event::Frame { frame, .. } => Some(frame),
        _ => None,
    });
    match frame {
        Some(f)
            if f.session == aether_ddt2::session::id::CHAT
                && f.kind == aether_ddt2::session::chat::TEXT =>
        {
            let src = String::from_utf8_lossy(&f.src).trim().to_string();
            let dst = String::from_utf8_lossy(&f.dst).trim().to_string();
            FromSend::Go(Pending {
                who: token.map(Out::Chat),
                text: chat_text(&src, &dst, &String::from_utf8_lossy(&f.payload)),
            })
        }
        _ => FromSend::Refused(token.map(|t| PortEvt::NotTransmitted {
            port: p.name.clone(),
            token: t,
            reason: "a text port carries chat lines and ICS-213 messages only".into(),
        })),
    }
}

pub async fn run_text(p: TextParams, cmd: mpsc::Receiver<PortCmd>, evt: mpsc::Sender<PortEvt>) {
    match p.modem.clone() {
        TextModem::Fldigi { address, mode } => run_fldigi(p, &address, &mode, cmd, evt).await,
        TextModem::Rpmi { address } => run_broadcasts(p, &address, cmd, evt).await,
    }
}

async fn run_fldigi(
    p: TextParams,
    addr: &str,
    mode: &str,
    mut cmd: mpsc::Receiver<PortCmd>,
    evt: mpsc::Sender<PortEvt>,
) {
    let state = |s: &'static str, d: String| PortEvt::State {
        port: p.name.clone(),
        state: s,
        detail: Some(d),
    };
    let mut queue: VecDeque<Pending> = VecDeque::new();
    loop {
        match call(addr, "modem.set_by_name", &[Param::Str(mode)]).await {
            Ok(v) if v.text().contains("No such modem") => {
                let _ = evt
                    .send(state("absent", format!("fldigi has no mode {mode}")))
                    .await;
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                let mut out = vec![state("backoff", format!("{}: {e}", p.modem.describe()))];
                while let Ok(c) = cmd.try_recv() {
                    if let PortCmd::Send { token: Some(t), .. } = c {
                        out.push(PortEvt::NotTransmitted {
                            port: p.name.clone(),
                            token: t,
                            reason: "fldigi is not reachable".into(),
                        });
                    } else if let PortCmd::Text { id, .. } = c {
                        out.push(PortEvt::TextSent {
                            port: p.name.clone(),
                            id,
                            result: Err("fldigi is not reachable".into()),
                        });
                    }
                }
                out.extend(
                    queue
                        .drain(..)
                        .filter_map(|q| sent(&p, q.who, Err("fldigi is not reachable".into()))),
                );
                if !emit(&evt, out).await {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        }
        let _ = evt.send(state("up", p.modem.describe())).await;
        p.tap.note(&format!("up: {}", p.modem.describe()));
        let mut scanner = Scanner::default();
        // The transmission under way: what, since when, until when at most.
        let mut sending: Option<(Option<Out>, u64)> = None;
        let mut busy_since: Option<Instant> = None;
        let epoch = Instant::now();
        let now = || epoch.elapsed().as_millis() as u64;
        let lost: String = 'conn: loop {
            // Received text.
            match call(addr, "rx.get_data", &[]).await {
                Ok(Xv::Bytes(b)) if !b.is_empty() => {
                    p.tap.rx(&b);
                    let ev = found_events(&p, scanner.feed(&b));
                    if !emit(&evt, ev).await {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => break 'conn e,
            }
            // The transmission under way.
            if let Some((_, until)) = &sending {
                match call(addr, "main.get_trx_state", &[]).await {
                    Ok(v) if v.text() == "RX" => {
                        let (who, _) = sending.take().expect("checked");
                        if !emit(&evt, sent(&p, who, Ok(())).into_iter().collect()).await {
                            return;
                        }
                    }
                    Ok(_) if now() > *until => {
                        let _ = call(addr, "main.abort", &[]).await;
                        let (who, _) = sending.take().expect("checked");
                        let ev = sent(
                            &p,
                            who,
                            Err("fldigi did not finish the transmission; it was stopped".into()),
                        );
                        if !emit(&evt, ev.into_iter().collect()).await {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => break 'conn e,
                }
            } else if let Some(next) = queue.front() {
                // Wait while the channel is busy, up to a minute.
                let busy = match (
                    call(addr, "modem.get_quality", &[]).await,
                    call(addr, "main.get_squelch_level", &[]).await,
                ) {
                    (Ok(q), Ok(l)) => {
                        let (q, l) = (
                            q.text().parse::<f64>().unwrap_or(0.0),
                            l.text().parse::<f64>().unwrap_or(100.0),
                        );
                        q > l
                    }
                    _ => false,
                };
                let waited = busy_since.get_or_insert_with(Instant::now).elapsed();
                if !busy || waited > Duration::from_secs(60) {
                    busy_since = None;
                    let text = next.text.clone();
                    p.tap.tx(text.as_bytes());
                    let go = async {
                        call(addr, "modem.set_by_name", &[Param::Str(mode)]).await?;
                        call(addr, "text.add_tx_queu", &[Param::Str(&text)]).await?;
                        call(addr, "main.tx", &[]).await
                    };
                    if let Err(e) = go.await {
                        break 'conn e;
                    }
                    let q = queue.pop_front().expect("front was there");
                    sending = Some((q.who, now() + 2 * air_ms(mode, text.len()) + 30_000));
                }
            }
            tokio::select! {
                c = cmd.recv() => match c {
                    None => return,
                    Some(PortCmd::Send { bytes, token, .. }) => match from_send(&p, &bytes, token) {
                        FromSend::Go(q) => queue.push_back(q),
                        FromSend::Refused(ev) => if !emit(&evt, ev.into_iter().collect()).await { return; },
                    },
                    Some(PortCmd::Text { id, text }) => queue.push_back(Pending { who: Some(Out::Message(id)), text }),
                    Some(_) => {}
                },
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        };
        p.tap.note(&format!("lost: {lost}"));
        let mut out = vec![state("backoff", lost.clone())];
        if let Some((who, _)) = sending.take() {
            out.extend(sent(
                &p,
                who,
                Err(format!("fldigi was lost while sending: {lost}")),
            ));
        }
        out.extend(
            queue
                .drain(..)
                .filter_map(|q| sent(&p, q.who, Err("fldigi was lost".into()))),
        );
        if !emit(&evt, out).await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Text through an RPMI modem's broadcasts.
async fn run_broadcasts(
    p: TextParams,
    addr: &str,
    mut cmd: mpsc::Receiver<PortCmd>,
    evt: mpsc::Sender<PortEvt>,
) {
    let state = |s: &'static str, d: String| PortEvt::State {
        port: p.name.clone(),
        state: s,
        detail: Some(d),
    };
    let rp = super::rpmi::RpmiParams {
        tap: p.tap.clone(),
        name: p.name.clone(),
        callsign: p.callsign.clone(),
        modem: super::rpmi::Modem::Adapter {
            address: addr.to_string(),
        },
        bandwidth: None,
        idle_ms: 60_000,
        listen: false,
        app: p.app.clone(),
    };
    loop {
        let mut kept = Vec::new();
        let (mut c, can, modem) = match super::rpmi::open(addr, &rp, &mut kept).await {
            Ok(x) => x,
            Err(e) => {
                let _ = evt
                    .send(state("backoff", format!("{}: {e}", p.modem.describe())))
                    .await;
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        if !can {
            let _ = evt
                .send(state(
                    "absent",
                    format!("{modem} carries no broadcasts, which a text port needs"),
                ))
                .await;
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        }
        let _ = evt.send(state("up", format!("{modem}, broadcasts"))).await;
        let mut scanner = Scanner::default();
        // Broadcasts sent and not yet reported, by their `ref`.
        let mut waiting: Vec<(String, Option<Out>)> = Vec::new();
        let mut next_ref = 1u64;
        let lost: String = loop {
            tokio::select! {
                ev = c.next() => match ev {
                    Ok(RpmiEvent::Broadcast { data, .. }) => {
                        p.tap.rx(&data);
                        if !emit(&evt, found_events(&p, scanner.feed(&data))).await { return; }
                    }
                    Ok(RpmiEvent::BroadcastSent { reference, sent: ok, text }) => {
                        let r = reference.map(|v| v.to_string().trim_matches('"').to_string());
                        if let Some(i) = waiting.iter().position(|(w, _)| Some(w) == r.as_ref()) {
                            let (_, who) = waiting.remove(i);
                            let res = if ok { Ok(()) } else { Err(text.unwrap_or_else(|| "the modem did not send it".into())) };
                            if !emit(&evt, sent(&p, who, res).into_iter().collect()).await { return; }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => break e,
                },
                cm = cmd.recv() => {
                    let pending = match cm {
                        None => return,
                        Some(PortCmd::Send { bytes, token, .. }) => match from_send(&p, &bytes, token) {
                            FromSend::Go(q) => Some(q),
                            FromSend::Refused(ev) => { if !emit(&evt, ev.into_iter().collect()).await { return; } None }
                        },
                        Some(PortCmd::Text { id, text }) => Some(Pending { who: Some(Out::Message(id)), text }),
                        Some(_) => None,
                    };
                    if let Some(q) = pending {
                        let r = format!("t{next_ref}");
                        next_ref += 1;
                        p.tap.tx(q.text.as_bytes());
                        let m = c.host.broadcast(q.text.as_bytes(), Some(&r));
                        if let Err(e) = c.send(&m).await {
                            break e.to_string();
                        }
                        waiting.push((r, q.who));
                    }
                }
            }
        };
        let mut out = vec![state("backoff", lost.clone())];
        out.extend(
            waiting
                .drain(..)
                .filter_map(|(_, who)| sent(&p, who, Err(format!("the modem was lost: {lost}")))),
        );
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
    fn chat_lines_go_and_come_as_to_de_from() {
        assert_eq!(
            chat_text("KK4ODA", "CQCQCQ", "net check-in"),
            "CQ DE KK4ODA: net check-in\n"
        );
        assert_eq!(
            chat_text("KK4ODA", "W4DRS", "two\nlines"),
            "W4DRS DE KK4ODA: two lines\n"
        );
        assert_eq!(
            read_chat("CQ DE W4DRS: anyone on?"),
            (
                Some("W4DRS".into()),
                Some("CQCQCQ".into()),
                "anyone on?".into()
            )
        );
        assert_eq!(read_chat("e5 tt noise"), (None, None, "e5 tt noise".into()));
        assert_eq!(read_chat("THE DE NOTE: x").0, None);
    }

    #[test]
    fn xmlrpc_requests_and_answers() {
        let r = xmlrpc_request("text.add_tx_queu", &[Param::Str("a<b & c")]);
        assert!(r.contains("<methodName>text.add_tx_queu</methodName>"));
        assert!(r.contains("<string>a&lt;b &amp; c</string>"));
        let ok = "<?xml version=\"1.0\"?><methodResponse><params><param><value>RX</value></param></params></methodResponse>";
        assert_eq!(xmlrpc_value(ok).unwrap(), Xv::Text("RX".into()));
        let b64 = "<methodResponse><params><param><value><base64>Q1EgREU=</base64></value></param></params></methodResponse>";
        assert_eq!(xmlrpc_value(b64).unwrap(), Xv::Bytes(b"CQ DE".to_vec()));
        let fault = "<methodResponse><fault><value><struct><member><name>faultCode</name><value><i4>1</i4></value></member><member><name>faultString</name><value><string>no such method</string></value></member></struct></value></fault></methodResponse>";
        assert_eq!(xmlrpc_value(fault).unwrap_err(), "no such method");
        assert_eq!(xml_unescape("&lt;&#65;&#x42;&amp;"), "<AB&");
    }

    #[test]
    fn modems_and_modes_are_checked() {
        assert!(TextModem::from_config("fldigi", None, "MT63-2KL").is_ok());
        assert!(TextModem::from_config("fldigi", None, "PSK31").is_err());
        assert!(TextModem::from_config("flmsg", None, "MT63-2KL").is_err());
        assert_eq!(
            TextModem::from_config("rpmi", None, "MT63-2KL").unwrap(),
            TextModem::Rpmi {
                address: "127.0.0.1:8600".into()
            }
        );
    }
}
