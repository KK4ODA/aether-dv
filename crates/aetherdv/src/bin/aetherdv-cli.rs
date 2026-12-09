//! `aetherdv-cli`: minimal terminal client for a running `aetherdv`.
//!
//! ```text
//! aetherdv-cli [--api 127.0.0.1:7373] [--token-file PATH] COMMAND
//!   ports                         list ports and their state
//!   stations                      list heard stations
//!   send PORT DST TEXT...         send chat (DST = CQCQCQ or a callsign)
//!   history [PORT] [N]            recent chat lines (all ports if PORT omitted)
//!   ping PORT CALL                legacy ping
//!   version PORT CALL             ask a station for its version/capabilities
//!   send-file PORT CALL PATH [--confirm-reflector]
//!                                 send a file (legacy D-RATS file transfer); on a
//!                                 port in reflector scope it must be confirmed
//!   transfers [all]               active transfers (or all, newest first)
//!   cancel ID                     cancel an active transfer
//!   ics213 CALL SUBJECT MESSAGE [field=value...]
//!                                 create an ICS-213 draft to CALL (prints its id);
//!                                 RELAY;CALL sends it through a relay
//!   msg-send ID [PORT]            send (or retry) a message; PORT defaults to
//!                                 where CALL was last heard
//!   msg-cancel ID                 stop a queued or sending message
//!   link PORT drats|ecc           D-RATS compatible mode on or off for PORT
//!   relay [on|off] [maxRfBytes=N] [perHourRf=N] [holdHours=N]
//!                                 show or change the relay settings
//!   messages [FOLDER]             inbox, outbox, sent, drafts (default: all)
//!   msg ID                        show a message's fields and delivery events
//!   positions [CALL]              latest position of every station, or CALL's history
//!   send-position PORT [dprs|nmea]  send our configured [position] once
//!   radio-mode PORT               read the radio's DV Fast Data setting over CI-V
//!   radio-mode PORT fast|slow --confirm
//!                                 change it (needs civ.allow_set = true)
//!   route PORT                    the radio's route vs this port's scope, and the channel
//!   route PORT confirm            confirm the route (radios without CI-V) or the reflector reach
//!   route PORT check              read the radio's UR/R1/R2 again (CI-V)
//!   route PORT apply --confirm    set UR/R1/R2 for the scope (CI-V, allow_set, tested models)
//!   repeaters PORT                the port's saved repeaters (repeater ports)
//!   repeaters PORT use|add|remove "CALL M" [repeater|reflector] [NAME]
//!                                 use, save or remove a repeater; `use` changes
//!                                 the port's route, then tune the radio to it
//!   pause PORT [MINUTES]          stop sending on PORT (until resumed, or for MINUTES)
//!   resume PORT                   send again
//!   repeater-check PORT           send a short check and report the repeater's acknowledgement
//!   capture-start PORT            start a wire capture (.aecap) on PORT
//!   capture-stop PORT             stop it; prints the file (read it with `aetherdv-cap show`)
//!   log [N]                       the last N engine log entries (default 50)
//!   bundle [captures]             write a support bundle (.tar), optionally with captures
//!   test start [WHAT YOU ARE TESTING...]
//!                                 radio test: record everything on every port
//!   test mark TEXT...             add a marker ("keyed voice", "changed R2"...)
//!   test finish                   stop, write the test bundle (.tar.gz) and print
//!                                 its summary, ready to paste
//!   test status                   is a test running?
//!   tail                          print chat, port, station and transfer events live
//! ```

use std::time::Duration;

use aetherdv::client;
use serde_json::{json, Value};

fn print_route(port: &str, p: &Value) {
    let r = &p["route"];
    if r.is_null() {
        println!("{port}: not a radio port");
        return;
    }
    let scope = match r["scope"].as_str() {
        Some("repeater") => "this repeater only",
        Some("reflector") => "the linked reflector",
        _ => "direct (simplex)",
    };
    println!(
        "{port}: {} {scope}; sending {}",
        r["repeater"]
            .as_str()
            .map(|x| format!("{x},"))
            .unwrap_or_default(),
        r["gate"].as_str().unwrap_or("?")
    );
    if let Some(m) = r["message"].as_str() {
        println!("  {m}");
    }
    let calls = &r["observed"]["calls"];
    if !calls.is_null() {
        println!(
            "  radio:    UR {:8} R1 {:8} R2 {:8}",
            calls["ur"].as_str().unwrap_or(""),
            calls["r1"].as_str().unwrap_or(""),
            calls["r2"].as_str().unwrap_or("")
        );
    }
    let req = &r["required"];
    if !req.is_null() {
        println!(
            "  required: UR {:8} R1 {:8} R2 {:8}",
            req["ur"].as_str().unwrap_or(""),
            req["r1"].as_str().unwrap_or(""),
            if req["r2"] == "" {
                "(blank)"
            } else {
                req["r2"].as_str().unwrap_or("")
            }
        );
    }
    println!(
        "  route known from: {}",
        match r["source"].as_str() {
            Some("civ") => "the radio (CI-V)",
            Some("operator") => "your confirmation",
            _ => "nothing yet",
        }
    );
    if let Some(l) = r["link"]["reflector"].as_str() {
        println!("  repeater linked to {l}");
    }
    let ch = &p["channel"];
    if !ch.is_null() {
        println!(
            "  channel: {}{}; busy detection: {}",
            ch["state"].as_str().unwrap_or("?"),
            ch["why"]
                .as_str()
                .map(|w| format!(" ({w})"))
                .unwrap_or_default(),
            ch["sources"]
                .as_array()
                .map(|v| v
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "))
                .unwrap_or_default()
        );
        if ch["airBudgetMs"].as_u64().unwrap_or(0) > 0 {
            println!(
                "  air time: {} s of {} s allowed in the window",
                ch["airUsedMs"].as_u64().unwrap_or(0) / 1000,
                ch["airBudgetMs"].as_u64().unwrap_or(0) / 1000
            );
        }
    }
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

/// The API client, exiting with the error message on failure.
struct Client(client::Client);

impl Client {
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.0
            .call(method, params)
            .unwrap_or_else(|e| die(&e.to_string()))
    }
}

fn line(c: &Value) -> String {
    let dir = if c["direction"] == "out" { ">" } else { "<" };
    let state = c["txState"]
        .as_str()
        .map(|s| format!("  [{s}]"))
        .unwrap_or_default();
    format!(
        "{} {:<10} {} {:<8} -> {:<8} {}{}",
        dir,
        c["portId"].as_str().unwrap_or("-"),
        c["kind"].as_str().unwrap_or(""),
        c["src"].as_str().unwrap_or(""),
        c["dst"].as_str().unwrap_or(""),
        c["body"].as_str().unwrap_or(""),
        state
    )
}

fn transfer(t: &Value) -> String {
    let total = t["totalBytes"].as_u64().unwrap_or(0);
    let done = t["doneBytes"].as_u64().unwrap_or(0);
    let pct = (done * 100).checked_div(total).unwrap_or(0);
    format!(
        "{}  {:<7} {:<8} {:<10} {:<9} {:>3}%  {}{}{}",
        t["id"].as_str().unwrap_or(""),
        t["direction"].as_str().unwrap_or(""),
        t["peer"].as_str().unwrap_or(""),
        t["portId"].as_str().unwrap_or("-"),
        t["state"].as_str().unwrap_or(""),
        pct,
        t["filename"].as_str().unwrap_or(""),
        t["stateReason"]
            .as_str()
            .map(|r| format!("  ({r})"))
            .unwrap_or_default(),
        if t["wrapWarning"] == true {
            "  [>256 blocks: delivery unconfirmable with legacy peers]"
        } else {
            ""
        },
    )
}

fn message(m: &Value) -> String {
    format!(
        "{}  {:<6} {:<10} {:<8} -> {:<8} {}",
        m["id"].as_str().unwrap_or(""),
        m["folder"].as_str().unwrap_or(""),
        m["state"].as_str().unwrap_or(""),
        m["src"].as_str().unwrap_or(""),
        m["dst"].as_str().unwrap_or(""),
        m["subject"].as_str().unwrap_or(""),
    )
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut api = "127.0.0.1:7373".to_string();
    let mut token_file = std::env::temp_dir().join("aetherdv.token");
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let flag = args.remove(0);
        let val = if args.is_empty() {
            die("missing flag value")
        } else {
            args.remove(0)
        };
        match flag.as_str() {
            "--api" => api = val,
            "--token-file" => token_file = val.into(),
            _ => die(&format!("unknown flag {flag}")),
        }
    }
    let token = std::fs::read_to_string(&token_file)
        .unwrap_or_else(|e| die(&format!("cannot read token {}: {e}", token_file.display())))
        .trim()
        .to_string();
    let mut c =
        Client(client::Client::connect(&api, &token, "aetherdv-cli").unwrap_or_else(|e| die(&e)));
    let hello = c.0.hello.clone();
    let cmd = args.first().cloned().unwrap_or_default();
    match cmd.as_str() {
        "ports" => {
            for p in c.call("ports.list", json!({})).as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<14} {:<11} {:<9} {:<12} {}",
                    p["name"].as_str().unwrap_or(""),
                    p["kind"].as_str().unwrap_or(""),
                    p["pathKind"].as_str().unwrap_or(""),
                    p["state"].as_str().unwrap_or(""),
                    p["detail"].as_str().unwrap_or("")
                );
            }
        }
        "stations" => {
            for s in c.call("stations.list", json!({})).as_array().cloned().unwrap_or_default() {
                println!("{:<9} {}", s["callsign"].as_str().unwrap_or(""), s["software"].as_str().unwrap_or("-"));
            }
        }
        "send" if args.len() >= 4 => {
            let r = c.call("chat.send", json!({ "portId": args[1], "dst": args[2], "body": args[3..].join(" ") }));
            println!("{}", line(&r));
        }
        "history" => {
            let port = args.get(1).filter(|a| a.parse::<u32>().is_err()).cloned();
            let n: u32 = args.iter().skip(1).find_map(|a| a.parse().ok()).unwrap_or(20);
            let mut v = c.call("chat.history", json!({ "portId": port, "limit": n })).as_array().cloned().unwrap_or_default();
            v.reverse();
            for l in v {
                println!("{}", line(&l));
            }
        }
        "ping" if args.len() == 3 => {
            c.call("stations.ping", json!({ "portId": args[1], "callsign": args[2] }));
            println!("ping sent; replies appear in `tail`");
        }
        "version" if args.len() == 3 => {
            c.call("stations.queryCapabilities", json!({ "portId": args[1], "callsign": args[2] }));
            println!("version request sent; the answer appears in `tail` and `stations`");
        }
        "send-file" if args.len() == 4 || (args.len() == 5 && args[4] == "--confirm-reflector") => {
            let path = std::fs::canonicalize(&args[3]).unwrap_or_else(|e| die(&format!("{}: {e}", args[3])));
            let r = c.call(
                "transfers.sendFile",
                json!({ "portId": args[1], "peer": args[2], "path": path, "confirmReflector": args.len() == 5 }),
            );
            println!("{}", transfer(&r));
        }
        "route" if (2..=4).contains(&args.len()) => {
            let r = match args.get(2).map(String::as_str) {
                None => c
                    .call("ports.list", json!({}))
                    .as_array()
                    .and_then(|v| v.iter().find(|p| p["id"] == args[1].as_str()).cloned())
                    .unwrap_or_else(|| die(&format!("no port {}", args[1]))),
                Some("confirm") => json!({ "route": c.call("ports.confirmRoute", json!({ "id": args[1] })) }),
                Some("check") => json!({ "route": c.call("ports.verifyRoute", json!({ "id": args[1] })) }),
                Some("apply") => json!({ "route": c.call(
                    "ports.applyRoute",
                    json!({ "id": args[1], "confirm": args.get(3).is_some_and(|a| a == "--confirm") }),
                ) }),
                Some(_) => die("route PORT [confirm|check|apply --confirm]"),
            };
            print_route(&args[1], &r);
        }
        "repeaters" if args.len() == 2 || (4..=6).contains(&args.len()) => {
            let route = match args.get(2).map(String::as_str) {
                None => c
                    .call("ports.list", json!({}))
                    .as_array()
                    .and_then(|v| v.iter().find(|p| p["id"] == args[1].as_str()).cloned())
                    .unwrap_or_else(|| die(&format!("no port {}", args[1])))["route"]
                    .clone(),
                Some(verb @ ("use" | "add" | "remove")) => {
                    let method = match verb {
                        "use" => "ports.useRepeater",
                        "add" => "ports.saveRepeater",
                        _ => "ports.removeRepeater",
                    };
                    let scope = args.get(4).map_or("repeater", String::as_str);
                    c.call(
                        method,
                        json!({ "id": args[1], "repeater": args[3], "scope": scope, "name": args.get(5) }),
                    )
                }
                Some(_) => die("repeaters PORT [use|add|remove \"CALL M\" [repeater|reflector] [NAME]]"),
            };
            match route["saved"]["favorites"].as_array() {
                None => println!("{}: direct (simplex); saved repeaters need via = \"repeater\" in [port.route]", args[1]),
                Some(list) => {
                    for f in list {
                        println!(
                            "{} {:<9} {:<9}{}{}",
                            if f["current"] == true { "*" } else { " " },
                            f["repeater"].as_str().unwrap_or(""),
                            f["scope"].as_str().unwrap_or(""),
                            f["name"].as_str().map(|n| format!(" {n}")).unwrap_or_default(),
                            if f["configFile"] == true { " (configuration file)" } else { "" },
                        );
                    }
                    println!("route: {}", route["gate"].as_str().unwrap_or("?"));
                }
            }
        }
        "pause" if args.len() == 2 || args.len() == 3 => {
            let minutes = args.get(2).map(|m| m.parse::<u64>().unwrap_or_else(|_| die("MINUTES must be a number")));
            c.call("ports.pause", json!({ "id": args[1], "minutes": minutes }));
            match minutes {
                Some(m) => println!("{}: sending paused for {m} min", args[1]),
                None => println!("{}: sending paused until `resume {}`", args[1], args[1]),
            }
        }
        "resume" if args.len() == 2 => {
            c.call("ports.resume", json!({ "id": args[1] }));
            println!("{}: sending resumed", args[1]);
        }
        "repeater-check" if args.len() == 2 => {
            c.call("diag.repeaterCheck", json!({ "id": args[1] }));
            println!("check sent; the result appears in `log` and `tail` (port.accessCheck)");
        }
        "transfers" => {
            let all = args.get(1).is_some_and(|a| a == "all");
            for t in c.call("transfers.list", json!({ "includeFinished": all })).as_array().cloned().unwrap_or_default() {
                println!("{}", transfer(&t));
            }
        }
        "cancel" if args.len() == 2 => {
            c.call("transfers.cancel", json!({ "id": args[1] }));
            println!("cancelled");
        }
        "ics213" if args.len() >= 4 => {
            let mut fields = serde_json::Map::new();
            fields.insert("subject".into(), json!(args[2]));
            fields.insert("message".into(), json!(args[3]));
            for kv in &args[4..] {
                let (k, v) = kv.split_once('=').unwrap_or_else(|| die(&format!("expected field=value, got {kv}")));
                fields.insert(k.into(), json!(v));
            }
            let r = c.call("messages.createDraft", json!({ "formId": "ICS213_US_OS", "fields": fields, "dst": args[1] }));
            println!("{}", message(&r));
        }
        "msg-send" if args.len() == 2 || args.len() == 3 => {
            let r = c.call("messages.send", json!({ "id": args[1], "portId": args.get(2) }));
            println!("{}", message(&r));
        }
        "link" if args.len() == 3 && matches!(args[2].as_str(), "drats" | "ecc") => {
            c.call("ports.setLink", json!({ "id": args[1], "mode": args[2] }));
            println!(
                "{}: {}",
                args[1],
                if args[2] == "drats" { "D-RATS compatible mode (plain frames)" } else { "error-corrected frames" }
            );
        }
        "msg-cancel" if args.len() == 2 => {
            let r = c.call("messages.cancel", json!({ "id": args[1] }));
            println!("{}", message(&r));
        }
        "relay" => {
            let mut set = serde_json::Map::new();
            for a in &args[1..] {
                match a.as_str() {
                    "on" => {
                        set.insert("enabled".into(), json!(true));
                    }
                    "off" => {
                        set.insert("enabled".into(), json!(false));
                    }
                    kv => {
                        let (k, v) = kv.split_once('=').unwrap_or_else(|| die(&format!("expected on, off or key=number, got {kv}")));
                        let n: u64 = v.parse().unwrap_or_else(|_| die(&format!("{k} must be a number")));
                        set.insert(k.into(), json!(n));
                    }
                }
            }
            let r = if set.is_empty() {
                c.call("messages.relaySettings", json!({}))
            } else {
                c.call("messages.setRelay", Value::Object(set))
            };
            println!(
                "relaying {}  largest on radio {} B  {} per hour on radio ({} in the last hour)  hold {} h  waiting {}",
                if r["enabled"] == true { "on" } else { "off" },
                r["maxRfBytes"],
                r["perHourRf"],
                r["sentRfLastHour"],
                r["holdHours"],
                r["held"]
            );
        }
        "messages" => {
            let folder = args.get(1).cloned();
            for m in c.call("messages.list", json!({ "folder": folder })).as_array().cloned().unwrap_or_default() {
                println!("{}", message(&m));
            }
        }
        "msg" if args.len() == 2 => {
            let m = c.call("messages.get", json!({ "id": args[1] }));
            println!("{}\nmid {}  form {}", message(&m), m["mid"].as_str().unwrap_or(""), m["formId"].as_str().unwrap_or(""));
            if let Some(f) = m["fields"].as_object() {
                for (k, v) in f {
                    if v.as_str().is_some_and(|v| !v.is_empty()) {
                        println!("  {k:<12} {}", v.as_str().unwrap_or("").replace('\n', "\n               "));
                    }
                }
            }
            for e in c.call("messages.events", json!({ "id": args[1] })).as_array().cloned().unwrap_or_default() {
                println!(
                    "  event {:<11} {:<9} hop {:<8} {}",
                    e["state"].as_str().unwrap_or(""),
                    e["portId"].as_str().unwrap_or("-"),
                    e["hop"].as_str().unwrap_or("-"),
                    e["evidence"].as_str().unwrap_or("")
                );
            }
        }
        "positions" => {
            let call = args.get(1).cloned();
            for p in c.call("stations.positions", json!({ "callsign": call })).as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<10} {:>10.5} {:>11.5} {:<4} {:<5} {}",
                    p["callsign"].as_str().unwrap_or(""),
                    p["lat"].as_f64().unwrap_or(0.0),
                    p["lon"].as_f64().unwrap_or(0.0),
                    p["sourceFmt"].as_str().unwrap_or(""),
                    p["symbol"].as_str().unwrap_or(""),
                    p["comment"].as_str().unwrap_or("")
                );
            }
        }
        "send-position" if args.len() == 2 || args.len() == 3 => {
            let r = c.call("stations.sendPosition", json!({ "portId": args[1], "format": args.get(2) }));
            println!("sent: {}", r["text"].as_str().unwrap_or("").trim_end());
        }
        "radio-mode" if (2..=4).contains(&args.len()) => {
            let r = match args.get(2).map(String::as_str) {
                None => c.call("ports.readRadioMode", json!({ "id": args[1] })),
                Some(m @ ("fast" | "slow")) => c.call(
                    "ports.setRadioMode",
                    json!({ "id": args[1], "fastData": m == "fast", "confirm": args.get(3).is_some_and(|a| a == "--confirm") }),
                ),
                Some(_) => die("radio-mode PORT [fast|slow --confirm]"),
            };
            println!(
                "{}: radio Fast Data {}; port configured for {} data{}",
                args[1],
                if r["fastData"] == true { "ON" } else { "OFF" },
                if r["configuredFast"] == true { "fast" } else { "slow" },
                if r["matches"] == true { "" } else { "  <-- MISMATCH: the radio transmits in the other mode (receiving works either way)" }
            );
        }
        "capture-start" if args.len() == 2 => {
            let r = c.call("diag.captureStart", json!({ "portId": args[1] }));
            println!("capturing {} to {}", args[1], r["path"].as_str().unwrap_or(""));
        }
        "capture-stop" if args.len() == 2 => {
            let r = c.call("diag.captureStop", json!({ "portId": args[1] }));
            println!("{} ({} bytes)", r["path"].as_str().unwrap_or(""), r["bytes"]);
        }
        "log" => {
            let n: u32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(50);
            let mut v = c.call("diag.events", json!({ "limit": n })).as_array().cloned().unwrap_or_default();
            v.reverse();
            for e in v {
                println!(
                    "{} {:<5} {:<10} {}",
                    e["at"],
                    e["level"].as_str().unwrap_or(""),
                    e["portId"].as_str().unwrap_or("-"),
                    e["message"].as_str().unwrap_or("")
                );
            }
        }
        "test" if args.len() >= 2 => match args[1].as_str() {
            "start" => {
                let r = c.call("diag.testStart", json!({ "description": args[2..].join(" ") }));
                println!(
                    "Test started: recording on {}.\nAdd markers with `aetherdv-cli test mark WHAT HAPPENED`, then `aetherdv-cli test finish`.",
                    r["ports"].as_array().map(|v| v.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
                );
            }
            "mark" if args.len() >= 3 => {
                c.call("diag.testMark", json!({ "text": args[2..].join(" ") }));
                println!("marked");
            }
            "finish" => {
                let r = c.call("diag.testFinish", json!({}));
                println!("{}", r["summary"].as_str().unwrap_or(""));
                println!("========================================");
                println!(
                    "Bundle: {} ({} kB)\nPaste the summary above into the chat. If asked for the full bundle, upload the file at\nhttps://github.com/KK4ODA/aether-dv/upload/test-results/bundles",
                    r["path"].as_str().unwrap_or(""),
                    r["bytes"].as_u64().unwrap_or(0) / 1024
                );
            }
            "status" => println!("{}", c.call("diag.testStatus", json!({}))),
            _ => die("test start [DESCRIPTION] | test mark TEXT | test finish | test status"),
        },
        "bundle" => {
            let caps = args.get(1).is_some_and(|a| a == "captures");
            let r = c.call("diag.supportBundle", json!({ "includeCaptures": caps }));
            println!("{}", r["path"].as_str().unwrap_or(""));
        }
        "tail" => {
            c.call("events.subscribe", json!({ "topics": ["chat.line", "port.state", "station.heard", "transfer.progress", "message.state", "station.position", "engine.event"] }));
            eprintln!("connected to aetherdv {} as {}", hello["engineVersion"], hello["profile"]);
            loop {
                let Some(p) = c.0.next_event(Duration::from_secs(3600)).unwrap_or_else(|e| die(&e.to_string())) else {
                    continue;
                };
                let p = &p;
                match p["topic"].as_str() {
                    Some("chat.line") => println!("{}", line(&p["data"])),
                    Some("transfer.progress") => println!("  {}", transfer(&p["data"])),
                    Some("message.state") => println!("  message {}", message(&p["data"]["message"])),
                    Some(topic) => println!("  [{topic}] {}", p["data"]),
                    None => {}
                }
            }
        }
        _ => die("usage: aetherdv-cli [--api ADDR] [--token-file PATH] ports|stations|send PORT DST TEXT|history [PORT] [N]|ping PORT CALL|version PORT CALL|send-file PORT CALL PATH [--confirm-reflector]|route PORT [confirm|check|apply --confirm]|repeaters PORT [use|add|remove CALL_M [SCOPE] [NAME]]|pause PORT [MINUTES]|resume PORT|repeater-check PORT|transfers [all]|cancel ID|ics213 CALL[;CALL] SUBJECT MESSAGE|msg-send ID [PORT]|msg-cancel ID|link PORT drats|ecc|relay [on|off] [maxRfBytes=N] [perHourRf=N] [holdHours=N]|messages [FOLDER]|msg ID|positions [CALL]|send-position PORT [dprs|nmea]|radio-mode PORT [fast|slow --confirm]|capture-start PORT|capture-stop PORT|log [N]|bundle [captures]|test start|mark|finish|status|tail"),
    }
}
