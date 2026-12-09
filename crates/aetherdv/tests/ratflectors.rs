//! Ratflectors added in the app (docs/ratflectors.md): added, used,
//! changed and removed while the engine runs, and back after a restart.
//! Validation level: Simulated (aether-rfd on loopback).

use std::time::Duration;

use aether_rfd::server::{Server, ServerConfig};
use aetherdv::config::Config;
use aetherdv::engine::{self, ApiEvent, Cmd, EngineHandle, RatflectorSpec};
use serde_json::Value;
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

async fn ports(h: &EngineHandle) -> Vec<Value> {
    ask(h, Cmd::Ports)
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn spec(name: &str, host: &str, tcp_port: u16) -> RatflectorSpec {
    RatflectorSpec {
        name: name.into(),
        host: host.into(),
        tcp_port,
        password: None,
    }
}

#[tokio::test]
async fn a_ratflector_added_in_the_app_works_at_once_and_after_a_restart() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");
    let b = engine::start(&config("W4DRS", port, &dir.path().join("b.db"))).unwrap();
    let mut b_ev = b.events.subscribe();

    {
        let a = engine::start(&config("KK4ODA", port, &db)).unwrap();
        let mut a_ev = a.events.subscribe();

        // Bad input is refused with a reason.
        for bad in [
            spec("net", "127.0.0.1", port),
            spec("club", "http://127.0.0.1", port),
            spec("club", "127.0.0.1", 0),
            spec("a/b", "127.0.0.1", port),
        ] {
            let rfl = bad.clone();
            assert!(
                ask(&a, |reply| Cmd::RatflectorAdd { rfl, reply })
                    .await
                    .is_err(),
                "{bad:?}"
            );
        }

        let rfl = spec("club", "127.0.0.1", port);
        ask(&a, |reply| Cmd::RatflectorAdd { rfl, reply })
            .await
            .unwrap();
        let changed = wait_for(&mut a_ev, "ports.changed", |e| e.topic == "ports.changed").await;
        assert!(changed
            .data
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "club"));
        wait_for(&mut a_ev, "club up", |e| {
            e.topic == "port.state" && e.data["portId"] == "club" && e.data["state"] == "up"
        })
        .await;
        let list = ports(&a).await;
        let club = list.iter().find(|p| p["id"] == "club").unwrap();
        assert_eq!(club["source"], "app");
        assert_eq!(club["address"], format!("127.0.0.1:{port}"));
        assert_eq!(club["login"], false);
        let net = list.iter().find(|p| p["id"] == "net").unwrap();
        assert_eq!(net["source"], "file");

        // Chat goes out on it.
        ask(&a, |reply| Cmd::ChatSend {
            port: "club".into(),
            dst: "W4DRS".into(),
            body: "via the club ratflector".into(),
            reply,
        })
        .await
        .unwrap();
        let got = wait_for(&mut b_ev, "chat at B", |e| {
            e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
        })
        .await;
        assert_eq!(got.data["body"], "via the club ratflector");

        // The configuration file's ratflector is not edited from the app.
        let err = ask(&a, |reply| Cmd::RatflectorEdit {
            id: "net".into(),
            host: "127.0.0.1".into(),
            tcp_port: port,
            password: None,
            reply,
        })
        .await
        .unwrap_err();
        assert!(
            err.message.contains("configuration file"),
            "{}",
            err.message
        );

        // A password is kept, and shown only as set.
        ask(&a, |reply| Cmd::RatflectorEdit {
            id: "club".into(),
            host: "127.0.0.1".into(),
            tcp_port: port,
            password: Some(Some("secret".into())),
            reply,
        })
        .await
        .unwrap();
        let club = ports(&a)
            .await
            .into_iter()
            .find(|p| p["id"] == "club")
            .unwrap();
        assert_eq!(club["login"], true);
        assert!(!club.to_string().contains("secret"));
    }

    // After a restart the ratflector is back, with its password.
    let a = engine::start(&config("KK4ODA", port, &db)).unwrap();
    let mut a_ev = a.events.subscribe();
    let club = ports(&a)
        .await
        .into_iter()
        .find(|p| p["id"] == "club")
        .expect("club restored");
    assert_eq!(club["login"], true);
    assert_eq!(club["source"], "app");

    ask(&a, |reply| Cmd::RatflectorRemove {
        id: "club".into(),
        reply,
    })
    .await
    .unwrap();
    wait_for(&mut a_ev, "ports.changed", |e| e.topic == "ports.changed").await;
    assert!(ports(&a).await.iter().all(|p| p["id"] != "club"));
    let err = ask(&a, |reply| Cmd::ChatSend {
        port: "club".into(),
        dst: "W4DRS".into(),
        body: "gone".into(),
        reply,
    })
    .await
    .unwrap_err();
    assert!(err.message.contains("club"), "{}", err.message);
    let err = ask(&a, |reply| Cmd::RatflectorRemove {
        id: "net".into(),
        reply,
    })
    .await
    .unwrap_err();
    assert!(
        err.message.contains("configuration file"),
        "{}",
        err.message
    );
}

async fn rfl_list(h: &EngineHandle) -> Vec<Value> {
    ask(h, Cmd::Ratflectors)
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

async fn set_enabled(h: &EngineHandle, id: &str, enabled: bool) -> Result<Value, engine::ApiError> {
    let id = id.to_string();
    ask(h, |reply| Cmd::RatflectorSetEnabled { id, enabled, reply }).await
}

#[tokio::test]
async fn a_disabled_ratflector_is_kept_off_until_enabled() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");
    let b = engine::start(&config("W4DRS", port, &dir.path().join("b.db"))).unwrap();
    let mut b_ev = b.events.subscribe();

    {
        let a = engine::start(&config("KK4ODA", port, &db)).unwrap();
        let mut a_ev = a.events.subscribe();
        let rfl = spec("club", "127.0.0.1", port);
        ask(&a, |reply| Cmd::RatflectorAdd { rfl, reply })
            .await
            .unwrap();
        wait_for(&mut a_ev, "club up", |e| {
            e.topic == "port.state" && e.data["portId"] == "club" && e.data["state"] == "up"
        })
        .await;

        set_enabled(&a, "club", false).await.unwrap();
        assert!(ports(&a).await.iter().all(|p| p["id"] != "club"));
        let list = rfl_list(&a).await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["enabled"], false);
        assert_eq!(list[0]["running"], false);
        assert_eq!(list[0]["address"], format!("127.0.0.1:{port}"));
        // Disabling twice is not an error.
        set_enabled(&a, "club", false).await.unwrap();
        // The configuration file's ratflector is not switched from the app.
        let err = set_enabled(&a, "net", false).await.unwrap_err();
        assert!(
            err.message.contains("configuration file"),
            "{}",
            err.message
        );
        assert!(set_enabled(&a, "nothere", false).await.is_err());

        // Editing a disabled one keeps it off.
        ask(&a, |reply| Cmd::RatflectorEdit {
            id: "club".into(),
            host: "127.0.0.1".into(),
            tcp_port: port,
            password: Some(Some("secret".into())),
            reply,
        })
        .await
        .unwrap();
        assert!(ports(&a).await.iter().all(|p| p["id"] != "club"));
        assert_eq!(rfl_list(&a).await[0]["login"], true);
    }

    // Still off after a restart, and still listed.
    let a = engine::start(&config("KK4ODA", port, &db)).unwrap();
    let mut a_ev = a.events.subscribe();
    assert!(ports(&a).await.iter().all(|p| p["id"] != "club"));
    assert_eq!(rfl_list(&a).await[0]["enabled"], false);

    // Enabled: it connects and carries chat again. aether-rfd has no user
    // list here, so the password is accepted.
    set_enabled(&a, "club", true).await.unwrap();
    wait_for(&mut a_ev, "club up", |e| {
        e.topic == "port.state" && e.data["portId"] == "club" && e.data["state"] == "up"
    })
    .await;
    let list = rfl_list(&a).await;
    assert_eq!(list[0]["enabled"], true);
    assert_eq!(list[0]["running"], true);
    ask(&a, |reply| Cmd::ChatSend {
        port: "club".into(),
        dst: "W4DRS".into(),
        body: "club is back".into(),
        reply,
    })
    .await
    .unwrap();
    let got = wait_for(&mut b_ev, "chat at B", |e| {
        e.topic == "chat.line" && e.data["direction"] == "in" && e.data["kind"] == "text"
    })
    .await;
    assert_eq!(got.data["body"], "club is back");
}

/// Design note 14 §1.3: an engine started from a profile keeps every
/// ratflector in that file, edits it there with its comments kept, and
/// moves the ones an older version kept in the database into it.
#[tokio::test]
async fn an_engine_started_from_a_profile_keeps_its_ratflectors_in_the_file() {
    let srv = Server::start("127.0.0.1:0", ServerConfig::default())
        .await
        .unwrap();
    let port = srv.local_addr.port();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("a.db");
    // What 0.3.25 left in the database.
    {
        let store = aether_store::Store::open(Some(&db)).unwrap();
        store
            .set_setting(
                "ratflectors",
                &format!(r#"[{{"name":"club","host":"127.0.0.1","tcpPort":{port}}}]"#),
                1,
            )
            .unwrap();
    }
    let file = dir.path().join("bench.toml");
    let text = format!(
        "# Bench station\ncallsign = \"KK4ODA\"\ndb = {:?}\n\n# The home ratflector\n[[port]]\nkind = \"ratflector\"\nname = \"net\"\nhost = \"127.0.0.1\"\ntcp_port = {port}   # private\n",
        db.to_str().unwrap()
    );
    std::fs::write(&file, &text).unwrap();
    let mut cfg = Config::parse(&text).unwrap();
    cfg.source = Some(file.clone());
    let a = engine::start(&cfg).unwrap();
    let mut a_ev = a.events.subscribe();

    // Moved into the file, and both run.
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        saved.contains("# The home ratflector") && saved.contains("# private"),
        "{saved}"
    );
    assert!(saved.contains("name = \"club\""), "{saved}");
    let names: Vec<String> = rfl_list(&a)
        .await
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["net", "club"]);
    for id in ["net", "club"] {
        wait_for(&mut a_ev, "up", |e| {
            e.topic == "port.state" && e.data["portId"] == id && e.data["state"] == "up"
        })
        .await;
    }

    // The file's own ratflector can now be disabled, changed and removed.
    set_enabled(&a, "net", false).await.unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("disabled = true"), "{saved}");
    assert!(!ports(&a).await.iter().any(|p| p["id"] == "net"));
    ask(&a, |reply| Cmd::RatflectorEdit {
        id: "club".into(),
        host: "localhost".into(),
        tcp_port: port,
        password: Some(Some("s3cret".into())),
        reply,
    })
    .await
    .unwrap();
    let c = Config::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(c.ports.iter().any(|p| matches!(p,
        aetherdv::config::PortConfig::Ratflector { name, host, password: Some(pw), .. }
            if name == "club" && host == "localhost" && pw == "s3cret")));
    ask(&a, |reply| Cmd::RatflectorRemove {
        id: "net".into(),
        reply,
    })
    .await
    .unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(!saved.contains("name = \"net\""), "{saved}");
    assert!(saved.contains("# Bench station"));

    // The database list is empty now, so nothing moves twice.
    let store = aether_store::Store::open(Some(&db)).unwrap();
    assert_eq!(store.setting("ratflectors").unwrap().as_deref(), Some("[]"));
}
