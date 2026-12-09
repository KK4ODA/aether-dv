//! Restart after the engine stopped mid-work (ADR-0007, roadmap E4). The
//! database is left as a killed engine leaves it: a chat line queued but
//! never handed to the radio, a message being sent, a transfer half done.
//! The next run must pick each one up. Validation level: Simulated.

use std::time::Duration;

use aether_rfd::server::{Server, ServerConfig};
use aether_store::{ChatLine, Direction, MessageEvent, Store, TransferRow};
use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, MsgCmd};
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
    what: &str,
    pred: impl Fn(&ApiEvent) -> bool,
) -> ApiEvent {
    timeout(Duration::from_secs(15), async {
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

fn config(call: &str, port: u16, db: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\ndb = {:?}\n[[port]]\nkind = \"ratflector\"\nname = \"net\"\nhost = \"127.0.0.1\"\ntcp_port = {port}\n",
        db.to_str().unwrap()
    ))
    .unwrap()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn work_left_by_a_stopped_engine_is_picked_up_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");

    // First run: a draft addressed to W4DRS, so the XML is real. Nothing
    // listens on port 9, so nothing goes out.
    let mid = {
        let a = engine::start(&config("KK4ODA", 9, &db)).unwrap();
        let d = ask(&a, |reply| {
            Cmd::Message(
                MsgCmd::CreateDraft {
                    form_id: "ICS213_US_OS".into(),
                    fields: json!({ "subject": "Cots", "message": "40 cots to shelter A" })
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
        d["id"].as_str().unwrap().to_string()
    };
    tokio::time::sleep(Duration::from_millis(300)).await;

    // What the killed run left: written as the engine writes it.
    let now = now_ms();
    let (fresh, stale) = {
        let s = Store::open(Some(&db)).unwrap();
        let line = |body: &str, at: i64| ChatLine {
            id: 0,
            port_id: Some("net".into()),
            direction: Direction::Out,
            src: "KK4ODA".into(),
            dst: "W4DRS".into(),
            kind: "text".into(),
            body: body.into(),
            at,
            tx_state: Some("queued".into()),
            frame_crc: None,
            receipt_at: None,
        };
        let fresh = s
            .insert_chat(&line("queued before the crash", now - 5_000))
            .unwrap();
        let stale = s
            .insert_chat(&line("queued yesterday", now - 86_400_000))
            .unwrap();
        for state in ["queued", "sending"] {
            s.set_message_state(
                &mid,
                Some("outbox"),
                None,
                state == "sending",
                &MessageEvent {
                    message_id: mid.clone(),
                    at: now - 4_000,
                    state: state.into(),
                    port_id: Some("net".into()),
                    path_kind: Some("internet".into()),
                    ..MessageEvent::default()
                },
            )
            .unwrap();
        }
        s.upsert_transfer(&TransferRow {
            receipt_at: None,
            receipt_by: None,
            id: "t-half".into(),
            message_id: None,
            direction: "send".into(),
            protocol: "legacy_file".into(),
            peer: "W4DRS".into(),
            port_id: Some("net".into()),
            filename: "plan.pdf".into(),
            sha256: None,
            total_bytes: 20_000,
            wire_bytes: None,
            block_size: 512,
            done_bytes: 9_216,
            state: "sending".into(),
            state_reason: None,
            retries: 0,
            wrap_warning: false,
            created_at: now - 60_000,
            updated_at: now - 3_000,
        })
        .unwrap();
        (fresh, stale)
    };

    // Second run, with W4DRS on the ratflector.
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let b = engine::start(&config("W4DRS", port, &dir.path().join("b.db"))).unwrap();
    let mut b_ev = b.events.subscribe();
    let a = engine::start(&config("KK4ODA", port, &db)).unwrap();
    let mut a_ev = a.events.subscribe();

    // The transfer ended at once; its progress is kept.
    let all = ask(&a, |reply| Cmd::Transfers {
        include_finished: true,
        limit: 500,
        reply,
    })
    .await
    .unwrap();
    let t = all
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "t-half")
        .expect("transfer listed")
        .clone();
    assert_eq!(t["state"], "failed", "{t}");
    assert!(
        t["stateReason"]
            .as_str()
            .unwrap_or_default()
            .contains("engine stopped"),
        "{t}"
    );

    // The fresh chat line goes out and arrives; the day-old one fails.
    let got = wait_for(&mut b_ev, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
    })
    .await;
    assert_eq!(got.data["body"], "queued before the crash");
    let history = ask(&a, |reply| Cmd::ChatHistory {
        port: Some("net".into()),
        limit: 10,
        reply,
    })
    .await
    .unwrap();
    let state_of = |id: i64| {
        history
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == id)
            .map(|l| l["txState"].as_str().unwrap_or_default().to_string())
    };
    assert_eq!(state_of(stale).as_deref(), Some("failed"));
    wait_for(&mut a_ev, "fresh line transmitted", |e| {
        e.topic == "chat.line" && e.data["id"] == fresh && e.data["txState"] == "transmitted"
    })
    .await;

    // The message is sent again and handed off; B has one copy.
    wait_for(&mut a_ev, "message handed off", |e| {
        e.topic == "message.state"
            && e.data["message"]["id"] == mid.as_str()
            && e.data["message"]["state"] == "handed_off"
    })
    .await;
    let inbox = ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::List {
                folder: Some("inbox".into()),
                limit: 50,
                offset: 0,
            },
            reply,
        )
    })
    .await
    .unwrap();
    let copies = inbox
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["subject"] == "Cots")
        .count();
    assert_eq!(copies, 1, "{inbox}");
    // B is Aether DV, so its receipt follows.
    wait_for(&mut a_ev, "message delivered", |e| {
        e.topic == "message.state"
            && e.data["message"]["id"] == mid.as_str()
            && e.data["message"]["state"] == "delivered"
    })
    .await;
    let events = ask(&a, |reply| {
        Cmd::Message(MsgCmd::Events { id: mid.clone() }, reply)
    })
    .await
    .unwrap();
    let states: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states,
        [
            "draft",
            "queued",
            "sending",
            "failed",
            "queued",
            "sending",
            "handed_off",
            "delivered"
        ]
    );
    srv.shutdown().await;
}

/// A transfer the engine is not tracking (its session ended without a
/// final state, or an older engine left it) can still be cancelled; the
/// row is marked failed and the lists stop showing it.
#[tokio::test]
async fn cancel_ends_a_transfer_with_no_live_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");
    let a = engine::start(&config("KK4ODA", 9, &db)).unwrap();
    let mut ev = a.events.subscribe();
    let now = now_ms();
    Store::open(Some(&db))
        .unwrap()
        .upsert_transfer(&TransferRow {
            receipt_at: None,
            receipt_by: None,
            id: "t-orphan".into(),
            message_id: None,
            direction: "receive".into(),
            protocol: "legacy_file".into(),
            peer: "KK4ODA-1".into(),
            port_id: Some("net".into()),
            filename: "test_2kb.txt".into(),
            sha256: None,
            total_bytes: 0,
            wire_bytes: None,
            block_size: 512,
            done_bytes: 0,
            state: "offering".into(),
            state_reason: None,
            retries: 0,
            wrap_warning: false,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let res = ask(&a, |reply| Cmd::CancelTransfer {
        id: "t-orphan".into(),
        reply,
    })
    .await
    .unwrap();
    assert_eq!(res["stateReason"], "cancelled");
    let e = wait_for(&mut ev, "transfer.progress", |e| {
        e.topic == "transfer.progress" && e.data["id"] == "t-orphan"
    })
    .await;
    assert_eq!(e.data["state"], "failed");

    let open = ask(&a, |reply| Cmd::Transfers {
        include_finished: false,
        limit: 500,
        reply,
    })
    .await
    .unwrap();
    assert!(open.as_array().unwrap().is_empty(), "{open}");

    // A second cancel says it has already ended; an unknown id is not found.
    for id in ["t-orphan", "t-none"] {
        assert!(ask(&a, |reply| Cmd::CancelTransfer {
            id: id.into(),
            reply,
        })
        .await
        .is_err());
    }
}
