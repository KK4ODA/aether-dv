//! The communications log (ICS-309): traffic between two engines on a
//! ratflector, listed in time order and saved as HTML and CSV.
//! Validation level: Simulated (aether-rfd on loopback).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

async fn wait_for(
    rx: &mut broadcast::Receiver<ApiEvent>,
    what: &str,
    pred: impl Fn(&ApiEvent) -> bool,
) -> ApiEvent {
    timeout(Duration::from_secs(20), async {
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

fn config(call: &str, port: u16, dir: &std::path::Path) -> Config {
    Config::parse(&format!(
        "callsign = \"{call}\"\ndb = {:?}\nfiles_dir = {:?}\n[[port]]\nkind = \"ratflector\"\nname = \"net\"\nhost = \"127.0.0.1\"\ntcp_port = {port}\n",
        dir.join("a.db").to_str().unwrap(),
        dir.join("received").to_str().unwrap(),
    ))
    .unwrap()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn query(from: i64, to: i64, port: Option<&str>) -> LogQuery {
    LogQuery {
        from,
        to,
        port: port.map(Into::into),
        positions: false,
    }
}

async fn entries(h: &EngineHandle, q: LogQuery) -> Value {
    ask(h, |reply| Cmd::Log(LogCmd::Entries(q), reply))
        .await
        .unwrap()
}

#[tokio::test]
async fn the_log_lists_the_traffic_in_order_and_saves_an_ics309() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = engine::start(&config("KK4ODA", port, da.path())).unwrap();
    let b = engine::start(&config("W4DRS", port, db.path())).unwrap();
    let (mut a_ev, mut b_ev) = (a.events.subscribe(), b.events.subscribe());
    let up = |e: &ApiEvent| e.topic == "port.state" && e.data["state"] == "up";
    wait_for(&mut a_ev, "A up", up).await;
    wait_for(&mut b_ev, "B up", up).await;
    let start = now_ms();

    // Chat both ways, with text that needs escaping in HTML and CSV.
    let tricky = "say \"hi\", <b>&</b>";
    ask(&a, |reply| Cmd::ChatSend {
        port: "net".into(),
        dst: "W4DRS".into(),
        body: tricky.into(),
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut b_ev, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["body"] == tricky
    })
    .await;
    ask(&b, |reply| Cmd::ChatSend {
        port: "net".into(),
        dst: "CQCQCQ".into(),
        body: "=1+1 net check".into(),
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, "chat at A", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
    })
    .await;
    // A ping is not traffic for the log.
    ask(&a, |reply| Cmd::Ping {
        port: "net".into(),
        callsign: "W4DRS".into(),
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, "ping reply", |e| {
        e.topic == "chat.line" && e.data["kind"] == "ping_rsp"
    })
    .await;

    // A file A -> B.
    let t = ask(&a, |reply| Cmd::SendData {
        port: "net".into(),
        peer: "W4DRS".into(),
        name: "sitrep.txt".into(),
        data: b"all quiet at the shelter".to_vec(),
        confirm_reflector: false,
        reply,
    })
    .await
    .unwrap();
    let tid = t["id"].as_str().unwrap().to_string();
    wait_for(&mut a_ev, "file done", |e| {
        e.topic == "transfer.progress" && e.data["id"] == tid.as_str() && e.data["state"] == "done"
    })
    .await;

    // An ICS-213 message B -> A.
    let draft = ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::CreateDraft {
                form_id: "ICS213_US_OS".into(),
                fields: json!({ "subject": "Need 40 cots", "message": "Shelter A." })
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
    let id = draft["id"].as_str().unwrap().to_string();
    let mid = draft["mid"].as_str().unwrap().to_string();
    ask(&b, |reply| {
        Cmd::Message(
            MsgCmd::Send {
                id,
                port: Some("net".into()),
            },
            reply,
        )
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, "message at A", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "received"
    })
    .await;
    wait_for(&mut b_ev, "message handed off", |e| {
        e.topic == "message.state" && e.data["message"]["state"] == "handed_off"
    })
    .await;
    let end = now_ms() + 1;

    // B runs Aether DV, so the file's receipt follows; wait for it.
    let mut got = entries(&a, query(start - 1, end, None)).await;
    for _ in 0..100 {
        if got["rows"][2]["state"] == "delivered" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        got = entries(&a, query(start - 1, end, None)).await;
    }
    assert_eq!(got["truncated"], false);
    let rows = got["rows"].as_array().unwrap();
    let summary: Vec<(&str, &str, &str, &str)> = rows
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap(),
                r["direction"].as_str().unwrap(),
                r["from"].as_str().unwrap(),
                r["to"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("chat", "out", "KK4ODA", "W4DRS"),
            ("chat", "in", "W4DRS", "CQCQCQ"),
            ("file", "out", "KK4ODA", "W4DRS"),
            ("message", "in", "W4DRS", "KK4ODA"),
        ],
        "{rows:#?}"
    );
    assert!(rows
        .windows(2)
        .all(|w| w[0]["at"].as_i64() <= w[1]["at"].as_i64()));
    assert_eq!(rows[0]["text"], tricky);
    assert_eq!(rows[0]["port"], "net");
    assert_eq!(rows[1]["state"], "received");
    assert!(rows[2]["text"]
        .as_str()
        .unwrap()
        .starts_with("File sitrep.txt ("));
    assert_eq!(rows[2]["state"], "delivered");
    assert_eq!(rows[3]["msgNo"], mid.as_str());
    assert_eq!(rows[3]["text"], "Need 40 cots");
    assert!(rows[..3].iter().all(|r| r["msgNo"].is_null()));

    // The sender's side has the message going out, and A's receipt.
    let mut out = Value::Null;
    for _ in 0..100 {
        let b_rows = entries(&b, query(start - 1, end, None)).await;
        out = b_rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "message")
            .unwrap()
            .clone();
        if out["state"] == "delivered" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        (out["direction"].as_str(), out["state"].as_str()),
        (Some("out"), Some("delivered"))
    );

    // Filters: another port, a period before the traffic, a bad period.
    let none = entries(&a, query(start - 1, end, Some("club"))).await;
    assert!(none["rows"].as_array().unwrap().is_empty());
    let before = entries(&a, query(start - 60_000, start - 1, None)).await;
    assert!(before["rows"].as_array().unwrap().is_empty());
    assert!(ask(&a, |reply| Cmd::Log(
        LogCmd::Entries(query(end, end, None)),
        reply
    ))
    .await
    .is_err());

    // Export: an incident name is required.
    let form = |incident: &str| engine::Ics309 {
        incident: incident.into(),
        operational_period: Some("Op period 1".into()),
        operator_name: "Pat <Smith>".into(),
        prepared_by: "Pat Smith, KK4ODA".into(),
        utc_offset_min: -300,
    };
    let f = form("  ");
    assert!(ask(&a, |reply| Cmd::Log(
        LogCmd::Export(query(start - 1, end, None), f),
        reply
    ))
    .await
    .is_err());
    let f = form("Flood/Drill: day 2");
    let saved = ask(&a, |reply| {
        Cmd::Log(LogCmd::Export(query(start - 1, end, None), f), reply)
    })
    .await
    .unwrap();
    assert_eq!(saved["rows"], 4);
    let html_path = std::path::PathBuf::from(saved["html"].as_str().unwrap());
    let csv_path = std::path::PathBuf::from(saved["csv"].as_str().unwrap());
    assert_eq!(html_path.parent().unwrap(), da.path().join("Logs"));
    let name = html_path.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("ICS-309 Flood Drill day 2 ") && name.ends_with(".html"),
        "{name}"
    );
    assert!(!name.contains(['/', '\\', ':']));
    assert_eq!(
        csv_path.file_stem().unwrap(),
        html_path.file_stem().unwrap()
    );

    let html = std::fs::read_to_string(&html_path).unwrap();
    assert!(html.contains("say &quot;hi&quot;, &lt;b&gt;&amp;&lt;/b&gt;"));
    assert!(!html.contains("<b>&</b>"));
    assert!(html.contains("Pat &lt;Smith&gt;, KK4ODA"));
    assert!(html.contains("Flood/Drill: day 2"));
    assert!(html.contains("Op period 1"));
    assert!(html.contains(&mid));
    assert!(html.contains("Times are UTC-05:00"));
    assert!(html.contains("1 of 1"));

    let csv = std::fs::read_to_string(&csv_path).unwrap();
    let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
    assert_eq!(
        lines[0],
        "Date,Time (UTC-05:00),Direction,Kind,From,To,Msg #,Message,State,Port"
    );
    assert_eq!(lines.len(), 6, "header, 4 rows and the final line end");
    assert!(
        lines[1].ends_with(",out,chat,KK4ODA,W4DRS,,\"say \"\"hi\"\", <b>&</b>\",transmitted,net")
            || lines[1]
                .ends_with(",out,chat,KK4ODA,W4DRS,,\"say \"\"hi\"\", <b>&</b>\",delivered,net"),
        "{}",
        lines[1]
    );
    assert!(lines[2].contains(",'=1+1 net check,"), "{}", lines[2]);

    // A second save in the same minute does not overwrite the first.
    let f = form("Flood/Drill: day 2");
    let again = ask(&a, |reply| {
        Cmd::Log(LogCmd::Export(query(start - 1, end, None), f), reply)
    })
    .await
    .unwrap();
    assert_ne!(again["html"], saved["html"]);
    assert!(html_path.exists());
}
