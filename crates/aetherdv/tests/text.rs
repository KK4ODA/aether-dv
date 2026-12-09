//! Text ports (design note 14 §4): two engines, each driving a simulated
//! fldigi over XML-RPC; what one transmits appears in the other's received
//! text. Messages go in flmsg's format, which the research note's example
//! also checks. Validation level: Simulated.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, MsgCmd};
use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot};
use tokio::time::timeout;

async fn ask(
    h: &EngineHandle,
    make: impl FnOnce(oneshot::Sender<Result<Value, engine::ApiError>>) -> Cmd,
) -> Result<Value, engine::ApiError> {
    let (tx, rx) = oneshot::channel();
    h.cmd.send(make(tx)).await.unwrap();
    rx.await.unwrap()
}

async fn wait_for(
    rx: &mut broadcast::Receiver<ApiEvent>,
    secs: u64,
    what: &str,
    pred: impl Fn(&ApiEvent) -> bool,
) -> ApiEvent {
    timeout(Duration::from_secs(secs), async {
        loop {
            let ev = rx.recv().await.expect("event stream");
            if pred(&ev) {
                return ev;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// One simulated fldigi: its mode, what it has received, whether it is
/// transmitting, and the methods it was called with.
#[derive(Default)]
struct Fldigi {
    mode: String,
    rx: Vec<u8>,
    tx_queue: String,
    calls: Vec<String>,
}

type Air = broadcast::Sender<(usize, String)>;

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(&s[i..j])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Serve one fldigi on a loopback port. A transmission takes 300 ms, then
/// its text reaches every other fldigi on `air`.
async fn fldigi(me: usize, air: Air) -> (u16, Arc<Mutex<Fldigi>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let st = Arc::new(Mutex::new(Fldigi::default()));
    let busy_until = Arc::new(Mutex::new(tokio::time::Instant::now()));
    {
        let (st, mut rx) = (st.clone(), air.subscribe());
        tokio::spawn(async move {
            while let Ok((from, text)) = rx.recv().await {
                if from != me {
                    st.lock().unwrap().rx.extend(text.as_bytes());
                }
            }
        });
    }
    let st2 = st.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let (st, air, busy_until) = (st2.clone(), air.clone(), busy_until.clone());
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    req.extend(&buf[..n]);
                    let t = String::from_utf8_lossy(&req).to_string();
                    if let Some(h) = t.find("\r\n\r\n") {
                        let len: usize = t[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().to_string())
                            })
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                let t = String::from_utf8_lossy(&req).to_string();
                let method = between(&t, "<methodName>", "</methodName>")
                    .unwrap_or("")
                    .to_string();
                let arg = between(&t, "<string>", "</string>")
                    .map(unescape)
                    .unwrap_or_default();
                let value = {
                    let mut f = st.lock().unwrap();
                    f.calls.push(method.clone());
                    match method.as_str() {
                        "modem.set_by_name" if arg.starts_with("MT63") => {
                            std::mem::replace(&mut f.mode, arg)
                        }
                        "modem.set_by_name" => "No such modem".into(),
                        "text.add_tx_queu" => {
                            f.tx_queue.push_str(&arg);
                            String::new()
                        }
                        "main.tx" => {
                            let text = std::mem::take(&mut f.tx_queue);
                            *busy_until.lock().unwrap() =
                                tokio::time::Instant::now() + Duration::from_millis(300);
                            let air = air.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(300)).await;
                                let _ = air.send((me, text));
                            });
                            String::new()
                        }
                        "main.get_trx_state" => {
                            if tokio::time::Instant::now() < *busy_until.lock().unwrap() {
                                "TX".into()
                            } else {
                                "RX".into()
                            }
                        }
                        "modem.get_quality" => "0".into(),
                        "main.get_squelch_level" => "10".into(),
                        "rx.get_data" => {
                            let b = std::mem::take(&mut f.rx);
                            format!(
                                "<base64>{}</base64>",
                                base64::engine::general_purpose::STANDARD.encode(b)
                            )
                        }
                        _ => String::new(),
                    }
                };
                let body = format!(
                    "<?xml version=\"1.0\"?><methodResponse><params><param><value>{value}</value></param></params></methodResponse>"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, st)
}

fn config(call: &str, port: u16, mode: &str, dir: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\ndb = {:?}\nfiles_dir = {:?}\n[[port]]\nkind = \"text\"\nname = \"MT63\"\naddress = \"127.0.0.1:{port}\"\nmode = \"{mode}\"\n",
        dir.join("a.db").to_str().unwrap(),
        dir.to_str().unwrap()
    ))
    .unwrap()
}

async fn up(h: &EngineHandle) -> Value {
    let mut ev = h.events.subscribe();
    loop {
        let ports = ask(h, Cmd::Ports).await.unwrap();
        if ports[0]["state"] == "up" {
            return ports[0].clone();
        }
        wait_for(&mut ev, 15, "port up", |e| e.topic == "port.state").await;
    }
}

/// The research note's example, built from flmsg's source.
const FLMSG_EXAMPLE: &str = "\n\n\n... start\n[WRAP:beg][WRAP:lf][WRAP:fn N0CALL-20261209-153000L-1.213]<flmsg>4.0.24\n:hdr_fm:22 \nN0CALL 20260912153000\n:hdr_ed:22 \nN0CALL 20260912152500\n<ics213>\n:inc:12 WINTER STORM\n:to:15 SHELTER MANAGER\n:p1:18 LINCOLN HS SHELTER\n:fm:13 EOC LOGISTICS\n:p2:15 LOGISTICS CHIEF\n:d1:10 2026-12-09\n:t1:5 1530L\n:sb:17 COTS AND BLANKETS\n:mg:69 20 cots and 40 blankets leave EOC at 1600L.\nConfirm receipt by radio.\n[WRAP:chksum 7414][WRAP:end]\n... end\n\n\n";

#[tokio::test]
async fn chat_and_ics213_go_as_mt63_text_and_flmsg_messages_arrive() {
    let (air, _) = broadcast::channel::<(usize, String)>(64);
    let (pa, fa) = fldigi(1, air.clone()).await;
    let (pb, fb) = fldigi(2, air.clone()).await;
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", pa, "MT63-2KL", da.path())).unwrap();
    let b = engine::start(&config("W4DRS", pb, "MT63-2KL", db.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    let mut b_ev = b.events.subscribe();
    let port = up(&a).await;
    up(&b).await;
    assert_eq!(
        (port["kind"].as_str(), port["pathKind"].as_str()),
        (Some("text"), Some("rf_text"))
    );
    assert_eq!(fa.lock().unwrap().mode, "MT63-2KL");

    // Chat to everyone.
    ask(&a, |reply| Cmd::ChatSend {
        port: "MT63".into(),
        dst: "CQCQCQ".into(),
        body: "net check-in, all stations".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, 20, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in"
    })
    .await;
    assert_eq!(
        (
            got.data["src"].as_str(),
            got.data["dst"].as_str(),
            got.data["body"].as_str()
        ),
        (
            Some("KK4ODA"),
            Some("CQCQCQ"),
            Some("net check-in, all stations")
        )
    );
    wait_for(&mut a_ev, 20, "transmitted at A", |e| {
        e.topic == "chat.line" && e.data["txState"] == "transmitted"
    })
    .await;

    // An ICS-213 goes as flmsg text and ends Unconfirmed.
    let d = ask(&a, |reply| {
        Cmd::Message(
            MsgCmd::CreateDraft {
                form_id: "ICS213_US_OS".into(),
                fields: json!({ "subject": "Shelter count", "message": "84 people at Lincoln HS.", "sender": "EOC" })
                    .as_object()
                    .unwrap()
                    .clone(),
                dst: Some("W4DRS".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    let id = d["id"].as_str().unwrap().to_string();
    ask(&a, |reply| {
        Cmd::Message(
            MsgCmd::Send {
                id: id.clone(),
                port: Some("MT63".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, 20, "message at B", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "received"
    })
    .await;
    assert_eq!(got.data["message"]["src"], "KK4ODA");
    assert_eq!(got.data["message"]["subject"], "Shelter count");
    let done = wait_for(&mut a_ev, 20, "unconfirmed at A", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "unconfirmed"
    })
    .await;
    assert_eq!(done.data["message"]["folder"], "sent");
    assert!(fa
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|c| c == "text.add_tx_queu"));

    // A message from an flmsg station, with noise around it.
    fb.lock()
        .unwrap()
        .rx
        .extend(format!("e5tn {FLMSG_EXAMPLE}").as_bytes());
    let got = wait_for(&mut b_ev, 20, "flmsg message at B", |e| {
        e.topic == "message.state" && e.data["message"]["src"] == "N0CALL"
    })
    .await;
    assert_eq!(got.data["message"]["subject"], "COTS AND BLANKETS");
    let full = ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::Get {
                id: got.data["message"]["id"].as_str().unwrap().into(),
            },
            reply,
        )
    })
    .await
    .unwrap();
    assert_eq!(
        full["fields"]["message"],
        "20 cots and 40 blankets leave EOC at 1600L.\nConfirm receipt by radio."
    );
    assert_eq!(full["fields"]["incident"], "WINTER STORM");

    // A damaged one is reported, not stored.
    fb.lock()
        .unwrap()
        .rx
        .extend(FLMSG_EXAMPLE.replace("COTS", "CATS").as_bytes());
    wait_for(&mut b_ev, 20, "damage logged", |e| {
        e.topic == "engine.event"
            && e.data["message"]
                .as_str()
                .is_some_and(|m| m.contains("not read: checksum"))
    })
    .await;

    // Files do not go over a text port.
    let err = ask(&a, |reply| Cmd::SendData {
        port: "MT63".into(),
        peer: "W4DRS".into(),
        name: "x.txt".into(),
        data: b"x".to_vec(),
        confirm_reflector: false,
        reply,
    })
    .await
    .unwrap_err();
    assert!(err.message.contains("not files"), "{}", err.message);
}

#[test]
fn text_settings_are_checked() {
    let base = |port: &str| {
        Config::parse(&format!(
            "callsign = \"KK4ODA\"\n[[port]]\nkind = \"text\"\nname = \"MT63\"\n{port}"
        ))
    };
    assert!(base("").is_ok());
    assert!(base("mode = \"MT63-1KS\"").is_ok());
    assert!(base("modem = \"rpmi\"").is_ok());
    assert!(base("mode = \"PSK31\"").is_err());
    assert!(base("modem = \"flmsg\"").is_err());
}

/// The other backend: text as RPMI broadcasts (the path for an MT63 modem
/// in Aether HF), on rpmi's simulated channel.
#[tokio::test]
async fn text_goes_as_rpmi_broadcasts_too() {
    use rpmi::channel::{Channel, StationConfig};
    let caps = rpmi::Caps {
        max_links: 1,
        broadcast: true,
        max_queue: 65_536,
        ..rpmi::Caps::default()
    };
    let st = |name: &str, prefix: &str| StationConfig {
        name: name.into(),
        modem: "the loopback adapter".into(),
        caps: caps.clone(),
        prefix: prefix.into(),
        frame_bytes: 128,
        dial_hz: None,
    };
    let mut ch = Channel::new();
    let (sa, sb) = (
        ch.add_station(st("KK4ODA", "a")),
        ch.add_station(st("W4DRS", "b")),
    );
    let server = rpmi::tcp::Server::new(ch, Duration::from_secs(10));
    let pa = server.listen(sa, "127.0.0.1:0").unwrap().port();
    let pb = server.listen(sb, "127.0.0.1:0").unwrap().port();
    let cfg = |call: &str, port: u16, dir: &std::path::Path| {
        Config::parse(&format!(
            "callsign = \"{call}\"\ndb = {:?}\n[[port]]\nkind = \"text\"\nname = \"MT63\"\nmodem = \"rpmi\"\naddress = \"127.0.0.1:{port}\"\n",
            dir.join("a.db").to_str().unwrap()
        ))
        .unwrap()
    };
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&cfg("KK4ODA", pa, da.path())).unwrap();
    let b = engine::start(&cfg("W4DRS", pb, db.path())).unwrap();
    let mut b_ev = b.events.subscribe();
    up(&a).await;
    up(&b).await;
    ask(&a, |reply| Cmd::ChatSend {
        port: "MT63".into(),
        dst: "W4DRS".into(),
        body: "by broadcast".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, 20, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in"
    })
    .await;
    assert_eq!(
        (got.data["src"].as_str(), got.data["dst"].as_str()),
        (Some("KK4ODA"), Some("W4DRS"))
    );
}
