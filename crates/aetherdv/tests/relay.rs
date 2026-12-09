//! Store-and-forward relays (design note 13 §2): a message routed through a
//! relay waits there until its addressee is heard, goes on, and the
//! addressee's receipt comes back to the origin through the relay.
//! Validation level: Simulated (two aether-rfd servers on loopback; the
//! relay is on both, the origin and the addressee on one each).

use std::time::Duration;

use aether_rfd::server::{Server, ServerConfig};
use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, LogCmd, LogQuery, MsgCmd};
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

async fn msg(h: &EngineHandle, c: MsgCmd) -> Result<Value, engine::ApiError> {
    ask(h, |reply| Cmd::Message(c, reply)).await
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

fn config(call: &str, ports: &[(&str, u16)], dir: &std::path::Path) -> Config {
    let mut t = format!(
        "callsign = \"{call}\"\ndb = {:?}\nfiles_dir = {:?}\nreceipt_wait_s = 5\n",
        dir.join("a.db").to_str().unwrap(),
        dir.to_str().unwrap()
    );
    for (name, port) in ports {
        t.push_str(&format!(
            "[[port]]\nkind = \"ratflector\"\nname = \"{name}\"\nhost = \"127.0.0.1\"\ntcp_port = {port}\n"
        ));
    }
    Config::parse(&t).unwrap()
}

async fn all_up(h: &EngineHandle, n: usize) {
    let mut ev = h.events.subscribe();
    loop {
        let ports = ask(h, Cmd::Ports).await.unwrap();
        let up = ports
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["state"] == "up")
            .count();
        if up == n {
            return;
        }
        wait_for(&mut ev, 15, "ports up", |e| e.topic == "port.state").await;
    }
}

async fn draft(h: &EngineHandle, dst: &str, subject: &str) -> Result<Value, engine::ApiError> {
    msg(
        h,
        MsgCmd::CreateDraft {
            form_id: "ICS213_US_OS".into(),
            fields: json!({ "subject": subject, "message": "Need 40 cots at the school." })
                .as_object()
                .unwrap()
                .clone(),
            dst: Some(dst.into()),
        },
    )
    .await
}

async fn states(h: &EngineHandle, id: &str) -> Vec<String> {
    msg(h, MsgCmd::Events { id: id.into() })
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["state"].as_str().unwrap().to_string())
        .collect()
}

async fn ping(h: &EngineHandle, port: &str, call: &str) {
    ask(h, |reply| Cmd::Ping {
        port: port.into(),
        callsign: call.into(),
        reply,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_relay_holds_a_message_until_the_addressee_is_heard_and_the_receipt_comes_back() {
    let north = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let south = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let (n, s) = (north.local_addr.port(), south.local_addr.port());
    let (da, dr, dx) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let a = engine::start(&config("KK4ODA", &[("net", n)], da.path())).unwrap();
    let r = engine::start(&config("W4DOC", &[("north", n), ("south", s)], dr.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    let mut r_ev = r.events.subscribe();
    all_up(&a, 1).await;
    all_up(&r, 2).await;

    // Relaying is off by default; the operator turns it on.
    let got = msg(&r, MsgCmd::RelayGet).await.unwrap();
    assert_eq!(got["enabled"], false);
    let set = msg(
        &r,
        MsgCmd::RelaySet(json!({ "enabled": true, "perHourRf": 5 })),
    )
    .await
    .unwrap();
    assert_eq!(
        (set["enabled"].as_bool(), set["perHourRf"].as_u64()),
        (Some(true), Some(5))
    );
    assert!(msg(&r, MsgCmd::RelaySet(json!({ "holdHours": 0 })))
        .await
        .is_err());

    // Bad routes are refused when the draft is made.
    for bad in [
        "KK4ODA;W4DRS",
        "W4DOC;W4DOC",
        "A1A;B1B;C1C;D1D",
        "W4DOC;CQCQCQ",
    ] {
        assert!(draft(&a, bad, "x").await.is_err(), "{bad}");
    }

    // A -> W4DRS through W4DOC. W4DRS is not on the air yet.
    let d = draft(&a, "w4doc ; w4drs", "Cots for the school")
        .await
        .unwrap();
    assert_eq!(d["dst"], "W4DOC;W4DRS");
    let id = d["id"].as_str().unwrap().to_string();
    msg(
        &a,
        MsgCmd::Send {
            id: id.clone(),
            port: Some("net".into()),
        },
    )
    .await
    .unwrap();
    let ev = wait_for(&mut a_ev, 20, "handed to the relay", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "handed_off"
    })
    .await;
    assert_eq!(ev.data["event"]["hop"], "W4DOC");
    let held = wait_for(&mut r_ev, 20, "held at the relay", |e| {
        e.topic == "message.state"
            && e.data["message"]["stateReason"]
                .as_str()
                .is_some_and(|r| r.contains("waiting for W4DRS to be heard"))
    })
    .await;
    assert_eq!(held.data["message"]["folder"], "outbox");
    assert_eq!(held.data["message"]["src"], "KK4ODA");
    let rid = held.data["message"]["id"].as_str().unwrap().to_string();
    assert_eq!(msg(&r, MsgCmd::RelayGet).await.unwrap()["held"], 1);

    // W4DRS comes up on the south ratflector and is heard by the relay.
    let x = engine::start(&config("W4DRS", &[("net", s)], dx.path())).unwrap();
    let mut x_ev = x.events.subscribe();
    all_up(&x, 1).await;
    ping(&x, "net", "W4DOC").await;

    let got = wait_for(&mut x_ev, 30, "W4DRS received it", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "received"
    })
    .await;
    assert_eq!(got.data["message"]["src"], "KK4ODA");
    assert_eq!(got.data["message"]["folder"], "inbox");
    assert_eq!(got.data["event"]["hop"], "W4DOC");
    let full = msg(
        &x,
        MsgCmd::Get {
            id: got.data["message"]["id"].as_str().unwrap().into(),
        },
    )
    .await
    .unwrap();
    assert!(full["xml"]
        .as_str()
        .unwrap()
        .contains("<e>KK4ODA</e><e>W4DOC</e><e>W4DRS</e>"));

    // The receipt goes back through the relay to the origin.
    let done = wait_for(&mut a_ev, 30, "delivered at the origin", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "delivered"
    })
    .await;
    assert_eq!(done.data["event"]["hop"], "W4DRS");
    assert_eq!(
        states(&a, &id).await,
        ["draft", "queued", "sending", "handed_off", "delivered"]
    );
    let rs = states(&r, &rid).await;
    assert_eq!(rs.first().map(String::as_str), Some("received"));
    assert!(
        rs.ends_with(&["sending".into(), "handed_off".into(), "delivered".into()]),
        "{rs:?}"
    );
    let rm = msg(&r, MsgCmd::Get { id: rid.clone() }).await.unwrap();
    assert_eq!(rm["folder"], "sent");

    // The relay's ICS-309 shows what it carried and for whom.
    let log = ask(&r, |reply| {
        Cmd::Log(
            LogCmd::Entries(LogQuery {
                from: 0,
                to: i64::MAX,
                port: None,
                positions: false,
            }),
            reply,
        )
    })
    .await
    .unwrap();
    let row = log["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "message")
        .expect("a message row")
        .clone();
    assert_eq!(row["from"], "KK4ODA");
    assert_eq!(row["to"], "W4DRS via W4DOC");
    assert_eq!(row["text"], "Relayed: Cots for the school");
    assert_eq!(row["state"], "delivered");
}

#[tokio::test]
async fn with_relaying_off_a_message_for_another_station_stays_in_the_inbox() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let p = srv.local_addr.port();
    let (da, dr) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", &[("net", p)], da.path())).unwrap();
    let r = engine::start(&config("W4DOC", &[("net", p)], dr.path())).unwrap();
    let mut r_ev = r.events.subscribe();
    all_up(&a, 1).await;
    all_up(&r, 1).await;
    let d = draft(&a, "W4DOC;W4DRS", "Nobody relays").await.unwrap();
    msg(
        &a,
        MsgCmd::Send {
            id: d["id"].as_str().unwrap().into(),
            port: Some("net".into()),
        },
    )
    .await
    .unwrap();
    // The note comes first; then the message lands in the inbox.
    wait_for(&mut r_ev, 20, "the reason logged", |e| {
        e.topic == "engine.event"
            && e.data["message"]
                .as_str()
                .is_some_and(|m| m.contains("not relayed: relaying is off"))
    })
    .await;
    let got = wait_for(&mut r_ev, 5, "kept at W4DOC", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "received"
    })
    .await;
    assert_eq!(got.data["message"]["folder"], "inbox");
}
