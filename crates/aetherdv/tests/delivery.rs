//! End-to-end receipts for messages and files (ADR-0012): the station that
//! stores the object says so, and a sender whose receipt was lost asks.
//! Validation level: Simulated (aether-rfd on loopback).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use aether_ddt2::envelope::{Deframer, Event};
use aether_rfd::server::{Server, ServerConfig};
use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, MsgCmd};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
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

/// A station on one ratflector at `port`, with the shortest receipt wait
/// (5 s), so the first query goes 10 s after the handoff.
fn config(call: &str, port: u16, dir: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\nfiles_dir = {:?}\nreceipt_wait_s = 5\n[[port]]\nkind = \"ratflector\"\nname = \"net\"\nhost = \"127.0.0.1\"\ntcp_port = {port}\n",
        dir.to_str().unwrap(),
    ))
    .unwrap()
}

async fn up(h: &EngineHandle) {
    let mut ev = h.events.subscribe();
    let ports = ask(h, Cmd::Ports).await.unwrap();
    if ports[0]["state"] == "up" {
        return;
    }
    wait_for(&mut ev, 15, "port up", |e| {
        e.topic == "port.state" && e.data["state"] == "up"
    })
    .await;
}

async fn send_ics213(from: &EngineHandle, to: &str, subject: &str) -> String {
    let draft = ask(from, |reply| {
        Cmd::Message(
            MsgCmd::CreateDraft {
                form_id: "ICS213_US_OS".into(),
                fields: json!({ "subject": subject, "message": "Shelter A needs 40 cots." })
                    .as_object()
                    .unwrap()
                    .clone(),
                dst: Some(to.into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    assert!(draft["xml"]
        .as_str()
        .unwrap()
        .contains("<receipt>1</receipt>"));
    let id = draft["id"].as_str().unwrap().to_string();
    ask(from, |reply| {
        Cmd::Message(
            MsgCmd::Send {
                id: id.clone(),
                port: Some("net".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    id
}

async fn states(h: &EngineHandle, id: &str) -> Vec<String> {
    let id = id.to_string();
    ask(h, |reply| Cmd::Message(MsgCmd::Events { id }, reply))
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["state"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn files_and_messages_are_confirmed_by_the_station_that_stored_them() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", port, da.path())).unwrap();
    let b = engine::start(&config("W4DRS", port, db.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    let mut b_ev = b.events.subscribe();
    up(&a).await;
    up(&b).await;

    // A file A -> B: handed off, then delivered with B's call and time.
    let t = ask(&a, |reply| Cmd::SendData {
        port: "net".into(),
        peer: "W4DRS".into(),
        name: "plan.txt".into(),
        data: b"Shift change at 1800. Bring radios.".to_vec(),
        confirm_reflector: false,
        reply,
    })
    .await
    .unwrap();
    let tid = t["id"].as_str().unwrap().to_string();
    let done = wait_for(&mut a_ev, 20, "file delivered at A", |e| {
        e.topic == "transfer.progress"
            && e.data["id"] == tid.as_str()
            && !e.data["receiptAt"].is_null()
    })
    .await;
    assert_eq!(done.data["state"], "done");
    assert_eq!(done.data["receiptBy"], "W4DRS");
    let list = ask(&a, |reply| Cmd::Transfers {
        include_finished: true,
        limit: 10,
        reply,
    })
    .await
    .unwrap();
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == tid.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["receiptBy"], "W4DRS");
    // B's received copy carries no receipt of its own.
    let blist = ask(&b, |reply| Cmd::Transfers {
        include_finished: true,
        limit: 10,
        reply,
    })
    .await
    .unwrap();
    assert!(blist
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["receiptAt"].is_null()));

    // An ICS-213 B -> A: handed off, then delivered on A's receipt.
    let mid = send_ics213(&b, "KK4ODA", "Need 40 cots").await;
    let ev = wait_for(&mut b_ev, 20, "message delivered at B", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "delivered"
    })
    .await;
    assert_eq!(ev.data["event"]["evidence"], "receipt");
    assert_eq!(ev.data["event"]["hop"], "KK4ODA");
    assert_eq!(ev.data["message"]["folder"], "sent");
    assert!(ev.data["message"]["stateReason"]
        .as_str()
        .unwrap()
        .starts_with("stored by KK4ODA at "));
    assert_eq!(
        states(&b, &mid).await,
        ["draft", "queued", "sending", "handed_off", "delivered"]
    );
}

/// A ratflector link from an engine that drops the first `drop` frames of
/// `kind` (chat session) the engine sends.
async fn dropping_proxy(server: u16, kind: u8, drop: usize) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let dropped = Arc::new(AtomicUsize::new(0));
    let counter = dropped.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = l.accept().await {
            let upstream = TcpStream::connect(("127.0.0.1", server)).await.unwrap();
            let (mut cr, mut cw) = client.into_split();
            let (mut ur, mut uw) = upstream.into_split();
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut ur, &mut cw).await;
            });
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut d = Deframer::default();
                let mut buf = [0u8; 4096];
                loop {
                    let n = match cr.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    let mut evs = Vec::new();
                    d.feed(&buf[..n], &mut evs);
                    for e in evs {
                        let bytes = match e {
                            Event::Frame { frame, wire } => {
                                if frame.session == 1
                                    && frame.kind == kind
                                    && counter.load(Ordering::SeqCst) < drop
                                {
                                    counter.fetch_add(1, Ordering::SeqCst);
                                    continue;
                                }
                                wire
                            }
                            Event::Outside(b) => b,
                            _ => continue,
                        };
                        if uw.write_all(&bytes).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    (port, dropped)
}

#[tokio::test]
async fn a_lost_receipt_is_recovered_by_asking() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    // B's first receipt never reaches the ratflector.
    let (via, dropped) = dropping_proxy(port, 0x42, 1).await;
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", port, da.path())).unwrap();
    let b = engine::start(&config("W4DRS", via, db.path())).unwrap();
    let mut a_ev = a.events.subscribe();
    up(&a).await;
    up(&b).await;

    // A learns from B's version reply that B runs Aether DV, so it may ask.
    ask(&a, |reply| Cmd::QueryCapabilities {
        port: "net".into(),
        callsign: "W4DRS".into(),
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, 15, "B's version", |e| {
        e.topic == "station.heard"
            && e.data["software"]
                .as_str()
                .is_some_and(|s| s.starts_with("Aether DV"))
    })
    .await;

    let mid = send_ics213(&a, "W4DRS", "Water at the school").await;
    wait_for(&mut a_ev, 20, "handed off", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "handed_off"
    })
    .await;
    // The receipt was dropped; 10 s after the handoff A asks, B answers.
    let ev = wait_for(&mut a_ev, 30, "delivered after a query", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "delivered"
    })
    .await;
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(ev.data["event"]["hop"], "W4DRS");
    assert_eq!(
        states(&a, &mid).await,
        ["draft", "queued", "sending", "handed_off", "delivered"]
    );
}
