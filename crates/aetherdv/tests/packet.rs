//! Packet ports (design note 14 §2): two engines on one simulated FM
//! channel, one through a KISS modem and one through an AGWPE modem, as
//! Direwolf and Soundmodem offer. The channel carries AX.25 frames from
//! each modem to the others. Validation level: Simulated.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_ddt2::{session, wrap, EscapeSet, Frame, PayloadEncoding};
use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, MsgCmd};
use aetherdv::ports::packet::{agw_frame, kiss_frame, parse_ui, AgwDecoder, KissDecoder};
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

/// A frame on the air: who sent it (a connection number) and its bytes.
type Air = broadcast::Sender<(usize, Vec<u8>)>;

/// A shared channel with a KISS port and an AGWPE port. Every AX.25 frame
/// a client sends reaches every other client, in its own protocol. Also
/// records the AGWPE kinds each client sent.
struct Channel {
    kiss: u16,
    agw: u16,
    air: Air,
    agw_kinds: Arc<Mutex<Vec<u8>>>,
}

async fn channel() -> Channel {
    let (air, _) = broadcast::channel::<(usize, Vec<u8>)>(1024);
    let kiss_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let agw_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ch = Channel {
        kiss: kiss_l.local_addr().unwrap().port(),
        agw: agw_l.local_addr().unwrap().port(),
        air: air.clone(),
        agw_kinds: Arc::new(Mutex::new(Vec::new())),
    };
    let next = Arc::new(Mutex::new(1usize));
    for (l, agw) in [(kiss_l, false), (agw_l, true)] {
        let (air, next, kinds) = (air.clone(), next.clone(), ch.agw_kinds.clone());
        tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                let me = {
                    let mut n = next.lock().unwrap();
                    *n += 1;
                    *n
                };
                let (mut r, mut w) = s.into_split();
                let mut rx = air.subscribe();
                tokio::spawn(async move {
                    while let Ok((from, f)) = rx.recv().await {
                        if from == me {
                            continue;
                        }
                        let wire = if agw {
                            let mut d = vec![0u8];
                            d.extend(&f);
                            agw_frame(0, b'K', &d)
                        } else {
                            kiss_frame(0, &f)
                        };
                        if w.write_all(&wire).await.is_err() {
                            return;
                        }
                    }
                });
                let (air, kinds) = (air.clone(), kinds.clone());
                tokio::spawn(async move {
                    let (mut k, mut a) = (KissDecoder::default(), AgwDecoder::default());
                    let mut buf = vec![0u8; 4096];
                    loop {
                        let n = match r.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        let frames: Vec<Vec<u8>> = if agw {
                            a.feed(&buf[..n])
                                .unwrap()
                                .into_iter()
                                .inspect(|(_, kind, _)| kinds.lock().unwrap().push(*kind))
                                .filter(|(_, kind, _)| *kind == b'K')
                                .map(|(_, _, d)| d[1..].to_vec())
                                .collect()
                        } else {
                            k.feed(&buf[..n])
                        };
                        for f in frames {
                            let _ = air.send((me, f));
                        }
                    }
                });
            }
        });
    }
    ch
}

fn config(call: &str, port: &str, dir: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\ndb = {:?}\nfiles_dir = {:?}\nreceipt_wait_s = 5\n{port}",
        dir.join("a.db").to_str().unwrap(),
        dir.to_str().unwrap()
    ))
    .unwrap()
}

async fn ready(h: &EngineHandle) {
    let mut ev = h.events.subscribe();
    loop {
        let ports = ask(h, Cmd::Ports).await.unwrap();
        if ports[0]["state"] == "ready" {
            return;
        }
        wait_for(&mut ev, 15, "port ready", |e| e.topic == "port.state").await;
    }
}

#[tokio::test]
async fn kiss_and_agwpe_stations_chat_and_exchange_a_message_on_one_channel() {
    let ch = channel().await;
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config(
        "KK4ODA",
        &format!("[[port]]\nkind = \"packet\"\nname = \"FM\"\nhost = \"127.0.0.1\"\ntcp_port = {}\ntxdelay_ms = 300\n", ch.kiss),
        da.path(),
    ))
    .unwrap();
    let b = engine::start(&config(
        "W4DRS-1",
        &format!("[[port]]\nkind = \"packet\"\nname = \"FM\"\nprotocol = \"agwpe\"\nhost = \"127.0.0.1\"\ntcp_port = {}\n", ch.agw),
        db.path(),
    ))
    .unwrap();
    let mut a_ev = a.events.subscribe();
    let mut b_ev = b.events.subscribe();
    let mut sniff = ch.air.subscribe();
    ready(&a).await;
    ready(&b).await;
    let ports = ask(&a, Cmd::Ports).await.unwrap();
    assert_eq!(ports[0]["kind"], "packet");
    assert!(
        ch.agw_kinds.lock().unwrap().contains(&b'k'),
        "raw frames asked for"
    );

    // Chat from A reaches B as proper AX.25 from KK4ODA to DRATS.
    ask(&a, |reply| Cmd::ChatSend {
        port: "FM".into(),
        dst: "W4DRS-1".into(),
        body: "over packet".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, 30, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
    })
    .await;
    assert_eq!(
        (got.data["src"].as_str(), got.data["body"].as_str()),
        (Some("KK4ODA"), Some("over packet"))
    );
    let (_, f) = timeout(Duration::from_secs(5), sniff.recv())
        .await
        .unwrap()
        .unwrap();
    let (src, info) = parse_ui(&f).expect("a UI frame");
    assert_eq!(src, "KK4ODA");
    assert!(info.len() <= 256);
    assert_eq!(&f[..6], b"DRATS ".map(|c| c << 1));
    // B's receipt comes back over AGWPE.
    wait_for(&mut a_ev, 30, "delivered at A", |e| {
        e.topic == "chat.line" && e.data["receipt"] == "delivered"
    })
    .await;

    // An ICS-213 from B to A is stored and confirmed.
    let d = ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::CreateDraft {
                form_id: "ICS213_US_OS".into(),
                fields: json!({ "subject": "Water", "message": "Potable water at the school." })
                    .as_object()
                    .unwrap()
                    .clone(),
                dst: Some("KK4ODA".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::Send {
                id: d["id"].as_str().unwrap().into(),
                port: Some("FM".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, 60, "message at A", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "received"
    })
    .await;
    let done = wait_for(&mut b_ev, 60, "delivered at B", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "delivered"
    })
    .await;
    assert_eq!(done.data["event"]["hop"], "KK4ODA");
    assert_eq!(done.data["event"]["pathKind"], "rf_packet");

    // D-RATS's plain TNC port writes its stream with no AX.25 header.
    let raw = Frame::new(
        0,
        session::id::CHAT,
        session::chat::TEXT,
        "W4OLD",
        "CQCQCQ",
        b"from a D-RATS TNC port".to_vec(),
    )
    .encode(PayloadEncoding::Never)
    .unwrap();
    let wire = wrap(&raw, &EscapeSet::legacy()).unwrap();
    ch.air.send((0, wire)).unwrap();
    let got = wait_for(&mut a_ev, 15, "D-RATS chat at A", |e| {
        e.topic == "chat.line" && e.data["src"] == "W4OLD"
    })
    .await;
    assert_eq!(got.data["body"], "from a D-RATS TNC port");
}

#[test]
fn packet_settings_are_checked() {
    let base = |port: &str| {
        Config::parse(&format!(
            "callsign = \"KK4ODA\"\n[[port]]\nkind = \"packet\"\nname = \"FM\"\n{port}"
        ))
    };
    assert!(base("host = \"127.0.0.1\"").is_ok());
    assert!(base("serial = \"COM7\"").is_ok());
    assert!(base("protocol = \"agwpe\"\nhost = \"127.0.0.1\"\nagw_port = 1").is_ok());
    for bad in [
        "",
        "host = \"h\"\nserial = \"COM7\"",
        "protocol = \"agwpe\"\nserial = \"COM7\"",
        "protocol = \"ax25\"\nhost = \"h\"",
        "host = \"h\"\nmodem = \"afsk300\"",
        "host = \"h\"\nlink = \"fast\"",
        "host = \"h\"\ndigipeaters = [\"WIDE1-1\", \"TOOLONGCALL\"]",
    ] {
        assert!(base(bad).is_err(), "{bad}");
    }
    let long = Config::parse(
        "callsign = \"KK4ODAX\"\n[[port]]\nkind = \"packet\"\nname = \"FM\"\nhost = \"h\"",
    );
    assert!(long.unwrap_err().to_string().contains("AX.25"));
}
