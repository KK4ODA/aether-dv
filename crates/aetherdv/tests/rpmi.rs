//! RPMI ports (design note 14 §3): two engines, each on a station of
//! RadioPost's simulated RPMI channel (`rpmi::channel`, served by
//! `rpmi::tcp::Server`), as if each drove an HF modem. Validation level:
//! Simulated.

use std::time::Duration;

use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, MsgCmd};
use rpmi::channel::{Channel, StationConfig};
use rpmi::tcp::Server;
use rpmi::Caps;
use serde_json::{json, Value};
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

fn channel(broadcasts: bool) -> (Server, u16, u16) {
    let caps = Caps {
        max_links: 1,
        delivery: true,
        broadcast: broadcasts,
        busy: true,
        max_queue: 65_536,
        ..Caps::default()
    };
    let station = |name: &str, prefix: &str| StationConfig {
        name: name.into(),
        modem: "the loopback adapter".into(),
        caps: caps.clone(),
        prefix: prefix.into(),
        frame_bytes: 128,
        dial_hz: None,
    };
    let mut ch = Channel::new();
    let a = ch.add_station(station("KK4ODA", "a"));
    let b = ch.add_station(station("W4DRS", "b"));
    let server = Server::new(ch, Duration::from_secs(10));
    let at_a = server.listen(a, "127.0.0.1:0").unwrap().port();
    let at_b = server.listen(b, "127.0.0.1:0").unwrap().port();
    (server, at_a, at_b)
}

fn config(call: &str, port: u16, idle_s: u64, dir: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\ndb = {:?}\nfiles_dir = {:?}\nreceipt_wait_s = 5\n[[port]]\nkind = \"rpmi\"\nname = \"HF\"\nmodem = \"adapter\"\naddress = \"127.0.0.1:{port}\"\nidle_s = {idle_s}\n",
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

#[tokio::test]
async fn two_stations_exchange_chat_a_message_and_a_file_through_rpmi_links() {
    let (_server, pa, pb) = channel(true);
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", pa, 10, da.path())).unwrap();
    let b = engine::start(&config("W4DRS", pb, 10, db.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    let mut b_ev = b.events.subscribe();
    let port = up(&a).await;
    up(&b).await;
    assert_eq!(
        (port["kind"].as_str(), port["pathKind"].as_str()),
        (Some("rpmi"), Some("rf_link"))
    );

    // A chat line to one station makes a call and goes on the link.
    ask(&a, |reply| Cmd::ChatSend {
        port: "HF".into(),
        dst: "W4DRS".into(),
        body: "over the modem".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, 20, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
    })
    .await;
    assert_eq!(got.data["body"], "over the modem");
    wait_for(&mut a_ev, 20, "transmitted at A", |e| {
        e.topic == "chat.line" && e.data["txState"] == "transmitted"
    })
    .await;

    // Chat to everyone goes as a broadcast.
    ask(&b, |reply| Cmd::ChatSend {
        port: "HF".into(),
        dst: "CQCQCQ".into(),
        body: "net check-in".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut a_ev, 20, "broadcast at A", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["body"] == "net check-in"
    })
    .await;
    assert_eq!(got.data["src"], "W4DRS");

    // An ICS-213 goes on a link and its receipt comes back.
    let d = ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::CreateDraft {
                form_id: "ICS213_US_OS".into(),
                fields: json!({ "subject": "Fuel", "message": "Generator fuel for 12 hours." })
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
                port: Some("HF".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    let done = wait_for(&mut b_ev, 60, "delivered at B", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "delivered"
    })
    .await;
    assert_eq!(done.data["event"]["hop"], "KK4ODA");
    assert_eq!(done.data["event"]["pathKind"], "rf_link");

    // A file, with its receipt.
    ask(&a, |reply| Cmd::SendData {
        port: "HF".into(),
        peer: "W4DRS".into(),
        name: "sitrep.txt".into(),
        data: b"All shelters open. Water and power at Lincoln HS.\n".repeat(40),
        confirm_reflector: false,
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, 60, "file receipt at A", |e| {
        e.topic == "transfer.progress"
            && e.data["direction"] == "send"
            && !e.data["receiptAt"].is_null()
    })
    .await;
}

#[tokio::test]
async fn without_broadcasts_chat_to_everyone_is_refused_and_a_failed_call_fails_the_line() {
    let (_server, pa, _pb) = channel(false);
    let da = tempfile::tempdir().unwrap();
    let a = engine::start(&config("KK4ODA", pa, 10, da.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    let port = up(&a).await;
    assert!(port["detail"]
        .as_str()
        .unwrap()
        .contains("one station at a time"));
    ask(&a, |reply| Cmd::ChatSend {
        port: "HF".into(),
        dst: "CQCQCQ".into(),
        body: "anyone?".into(),
        reply,
    })
    .await
    .unwrap();
    let ev = wait_for(&mut a_ev, 10, "refused", |e| {
        e.topic == "chat.line" && e.data["txState"] == "failed"
    })
    .await;
    assert!(
        ev.data["txReason"]
            .as_str()
            .unwrap_or_default()
            .contains("one station at a time")
            || ev.data.to_string().contains("one station at a time"),
        "{}",
        ev.data
    );
    // Nobody is W4XYZ on this channel: the call times out and the line fails.
    ask(&a, |reply| Cmd::ChatSend {
        port: "HF".into(),
        dst: "W4XYZ".into(),
        body: "are you there?".into(),
        reply,
    })
    .await
    .unwrap();
    let ev = wait_for(&mut a_ev, 30, "call failed", |e| {
        e.topic == "chat.line" && e.data["dst"] == "W4XYZ" && e.data["txState"] == "failed"
    })
    .await;
    assert!(
        ev.data.to_string().contains("the call to W4XYZ failed"),
        "{}",
        ev.data
    );
}

#[test]
fn rpmi_settings_are_checked() {
    let base = |port: &str| {
        Config::parse(&format!(
            "callsign = \"KK4ODA\"\n[[port]]\nkind = \"rpmi\"\nname = \"HF\"\n{port}"
        ))
    };
    for good in [
        "modem = \"vara-hf\"",
        "modem = \"aether\"\nbandwidth = 2300",
        "modem = \"adapter\"\naddress = \"127.0.0.1:8600\"",
    ] {
        assert!(base(good).is_ok(), "{good}");
    }
    for bad in ["", "modem = \"pactor\"", "modem = \"vara-fm\"\nidle_s = 5"] {
        assert!(base(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn an_idle_link_is_hung_up_and_the_next_line_calls_again() {
    let (server, pa, pb) = channel(false);
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", pa, 10, da.path())).unwrap();
    let b = engine::start(&config("W4DRS", pb, 10, db.path())).unwrap();
    let mut b_ev = b.events.subscribe();
    up(&a).await;
    up(&b).await;
    for (i, wait) in [(1, 0), (2, 13)] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        ask(&a, |reply| Cmd::ChatSend {
            port: "HF".into(),
            dst: "W4DRS".into(),
            body: format!("line {i}"),
            reply,
        })
        .await
        .unwrap();
        wait_for(&mut b_ev, 20, "line at B", |e| {
            e.topic == "chat.line" && e.data["body"] == format!("line {i}")
        })
        .await;
    }
    // Two calls: the first link was closed after 10 s with nothing to send.
    assert_eq!(server.with_channel(|c| c.placed().len()), 2);
}

/// The in-process bridge starts; with no VARA FM at the address the port
/// says so and keeps trying (RP-4 §2.1, `no-modem`).
#[tokio::test]
async fn the_vara_bridge_reports_a_modem_that_is_not_there() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = closed.local_addr().unwrap();
    drop(closed);
    let d = tempfile::tempdir().unwrap();
    let cfg = Config::parse(&format!(
        "callsign = \"KK4ODA\"\ndb = {:?}\n[[port]]\nkind = \"rpmi\"\nname = \"FM\"\nmodem = \"vara-fm\"\naddress = \"{addr}\"\n",
        d.path().join("a.db").to_str().unwrap()
    ))
    .unwrap();
    let a = engine::start(&cfg).unwrap();
    let mut ev = a.events.subscribe();
    let got = wait_for(&mut ev, 30, "backoff", |e| {
        e.topic == "port.state" && e.data["state"] == "backoff"
    })
    .await;
    let detail = got.data["detail"].as_str().unwrap();
    assert!(
        detail.contains("VARA FM") && detail.contains(&addr.to_string()),
        "{detail}"
    );
}
