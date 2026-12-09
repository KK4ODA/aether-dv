//! `aetherdv-soak`: crash and fault soak test (roadmap E4 and the Phase E
//! 72-hour soak). Validation level: Simulated.
//!
//! ```text
//! aetherdv-soak --dir DIR [--hours H | --minutes M] [--seed N]
//!               [--kill-mean-s 180] [--fault-mean-s 120] [--settle-s 600]
//!               [--bin DIR]
//! ```
//!
//! Runs two engines (`aetherdv`) and a ratflector (`aetherdv-rfd`) as real
//! processes. Each engine reaches the ratflector through a proxy in this
//! program that drops connections and stalls them (a half-open NAT path).
//! Traffic between the two engines runs throughout: chat lines, ICS-213
//! messages and small files, every one recorded when the engine's API
//! accepts it. At random times an engine or the ratflector is killed with
//! SIGKILL and restarted a few seconds later.
//!
//! When the time is up, faults and traffic stop, the stations settle, and
//! both databases are audited. The run fails if:
//! * an accepted chat line, message or transfer is missing from the
//!   sender's database (lost);
//! * a chat line is still queued, a message still queued or sending, or a
//!   transfer unfinished, at either station (stuck);
//! * a message the sender shows as handed off is not in the receiver's
//!   inbox, or is there more than once;
//! * an engine stopped without being killed;
//! * a database fails SQLite's integrity check.
//!
//! Chat lines that failed, or arrived twice after a resend, are counted but
//! are not failures: chat is sent at least once, and a radio path loses
//! lines. The report is `DIR/report.json`; the exit code is 1 on failure.
//!
//! A kill is a process crash. A power cut can lose, in addition, writes the
//! OS had not yet put on disk; the store commits with `synchronous=FULL` in
//! WAL mode, so a committed row is on disk before the engine acts on it.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aetherdv::client::Client;
use base64::Engine as _;
use serde_json::{json, Value};

fn die(m: &str) -> ! {
    eprintln!("{m}");
    std::process::exit(2)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn stamp() -> String {
    let s = unix_ms() / 1000;
    format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

macro_rules! say {
    ($($t:tt)*) => { println!("{} {}", stamp(), format!($($t)*)) };
}

// ---------------------------------------------------------------- random

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
    /// Exponentially distributed, with the given mean.
    fn exp(&mut self, mean_s: f64) -> Duration {
        Duration::from_secs_f64(-mean_s * (1.0 - self.unit()).ln())
    }
}

// ---------------------------------------------------------------- options

struct Opts {
    dir: PathBuf,
    run: Duration,
    seed: u64,
    kill_mean: f64,
    fault_mean: f64,
    settle: Duration,
    bin: PathBuf,
}

fn opts() -> Opts {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let mut o = Opts {
        dir: PathBuf::new(),
        run: Duration::from_secs(1800),
        seed: unix_ms(),
        kill_mean: 180.0,
        fault_mean: 120.0,
        settle: Duration::from_secs(600),
        bin: exe_dir,
    };
    let mut a = std::env::args().skip(1);
    while let Some(f) = a.next() {
        let mut v = || {
            a.next()
                .unwrap_or_else(|| die(&format!("{f} needs a value")))
        };
        let num = |s: String| -> f64 {
            s.parse()
                .unwrap_or_else(|_| die(&format!("not a number: {s}")))
        };
        match f.as_str() {
            "--dir" => o.dir = v().into(),
            "--hours" => o.run = Duration::from_secs_f64(num(v()) * 3600.0),
            "--minutes" => o.run = Duration::from_secs_f64(num(v()) * 60.0),
            "--seed" => o.seed = num(v()) as u64,
            "--kill-mean-s" => o.kill_mean = num(v()),
            "--fault-mean-s" => o.fault_mean = num(v()),
            "--settle-s" => o.settle = Duration::from_secs_f64(num(v())),
            "--bin" => o.bin = v().into(),
            "-h" | "--help" => die(
                "usage: aetherdv-soak --dir DIR [--hours H | --minutes M] [--seed N] \
                 [--kill-mean-s S] [--fault-mean-s S] [--settle-s S] [--bin DIR]",
            ),
            _ => die(&format!("unknown option {f}")),
        }
    }
    if o.dir.as_os_str().is_empty() {
        die("--dir is required (a new or empty folder for databases and logs)");
    }
    o.seed = o.seed.max(1);
    o
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or_else(|e| die(&format!("no free port: {e}")))
}

// ---------------------------------------------------------------- fault proxy

/// A TCP relay between an engine and the ratflector. `drop` closes every
/// connection; `stall` stops forwarding (both ways) without closing, as a
/// NAT that forgot the mapping does.
struct Proxy {
    epoch: AtomicU64,
    stall_until_ms: AtomicU64,
    stop: AtomicBool,
}

impl Proxy {
    fn start(listen: u16, upstream: u16) -> Arc<Proxy> {
        let p = Arc::new(Proxy {
            epoch: AtomicU64::new(0),
            stall_until_ms: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let l = TcpListener::bind(("127.0.0.1", listen))
            .unwrap_or_else(|e| die(&format!("proxy port {listen}: {e}")));
        let px = p.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                if px.stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(down) = c else { continue };
                let Ok(up) = TcpStream::connect(("127.0.0.1", upstream)) else {
                    let _ = down.shutdown(Shutdown::Both);
                    continue;
                };
                let epoch = px.epoch.load(Ordering::SeqCst);
                for (a, b) in [
                    (down.try_clone(), up.try_clone()),
                    (up.try_clone(), down.try_clone()),
                ] {
                    let (Ok(a), Ok(b)) = (a, b) else { continue };
                    let px = px.clone();
                    std::thread::spawn(move || pump(a, b, &px, epoch));
                }
            }
        });
        p
    }

    fn drop_all(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn stall(&self, d: Duration) {
        self.stall_until_ms
            .store(unix_ms() + d.as_millis() as u64, Ordering::SeqCst);
    }
}

fn pump(mut from: TcpStream, mut to: TcpStream, px: &Proxy, epoch: u64) {
    let _ = from.set_read_timeout(Some(Duration::from_millis(200)));
    let mut buf = [0u8; 16384];
    loop {
        if px.epoch.load(Ordering::SeqCst) != epoch || px.stop.load(Ordering::Relaxed) {
            break;
        }
        if unix_ms() < px.stall_until_ms.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

// ---------------------------------------------------------------- processes

struct Proc {
    name: &'static str,
    cmd: Vec<String>,
    log: PathBuf,
    child: Option<Child>,
    starts: u32,
    kills: u32,
    /// Exits we did not cause.
    crashes: Vec<String>,
}

impl Proc {
    fn start(&mut self) {
        if self.up() {
            return;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap_or_else(|e| die(&format!("{}: {e}", self.log.display())));
        let _ = writeln!(&log, "==== start {} at {}", self.starts + 1, stamp());
        let err = log.try_clone().unwrap_or_else(|e| die(&e.to_string()));
        let child = Command::new(&self.cmd[0])
            .args(&self.cmd[1..])
            .env("NO_COLOR", "1")
            .env("RUST_BACKTRACE", "1")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(err)
            .spawn()
            .unwrap_or_else(|e| die(&format!("cannot start {}: {e}", self.cmd[0])));
        self.child = Some(child);
        self.starts += 1;
    }

    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill(); // SIGKILL on Unix
            let _ = c.wait();
            self.kills += 1;
        }
    }

    /// Notes an exit we did not cause, and starts it again.
    fn check(&mut self) {
        let exited = match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(st))) => Some(st),
            _ => None,
        };
        if let Some(st) = exited {
            let note = format!("{} exited by itself ({st}) at {}", self.name, stamp());
            say!("FAULT {note}");
            self.crashes.push(note);
            self.child = None;
            self.start();
        }
    }

    fn up(&self) -> bool {
        self.child.is_some()
    }
}

// ---------------------------------------------------------------- stations

struct Station {
    call: &'static str,
    api: String,
    token_file: PathBuf,
    db: PathBuf,
    proc: Proc,
    client: Option<Client>,
}

impl Station {
    fn client(&mut self) -> Option<&mut Client> {
        if self.client.is_none() && self.proc.up() {
            let token = std::fs::read_to_string(&self.token_file).ok()?;
            self.client = Client::connect(&self.api, token.trim(), "aetherdv-soak").ok();
        }
        self.client.as_mut()
    }

    fn call(&mut self, method: &str, params: Value) -> Option<Value> {
        let c = self.client()?;
        match c.call(method, params) {
            Ok(v) => Some(v),
            Err(e) => {
                if e.code == -32000 {
                    self.client = None; // connection lost: reconnect next time
                }
                None
            }
        }
    }
}

#[derive(Clone)]
struct Item {
    kind: &'static str,
    from: usize,
    /// Chat line id (as text), message id or transfer id at the sender.
    id: String,
    /// Chat body, message mid or file name: what the receiver shows.
    tag: String,
}

fn station(dir: &Path, call: &'static str, letter: &str, proxy_port: u16, bin: &Path) -> Station {
    let sdir = dir.join(letter);
    std::fs::create_dir_all(sdir.join("files")).unwrap_or_else(|e| die(&e.to_string()));
    let api = format!("127.0.0.1:{}", free_port());
    let db = sdir.join(format!("{letter}.db"));
    let cfg = sdir.join("aether.toml");
    std::fs::write(
        &cfg,
        format!(
            "callsign = \"{call}\"\napi_listen = \"{api}\"\ndb = {:?}\nfiles_dir = {:?}\n\
             [[port]]\nkind = \"ratflector\"\nname = \"net\"\nhost = \"127.0.0.1\"\ntcp_port = {proxy_port}\n",
            db.to_string_lossy(),
            sdir.join("files").to_string_lossy()
        ),
    )
    .unwrap_or_else(|e| die(&e.to_string()));
    let token_file = sdir.join("aetherdv.token");
    Station {
        call,
        api,
        db,
        proc: Proc {
            name: call,
            cmd: vec![
                bin.join("aetherdv").to_string_lossy().into(),
                "--config".into(),
                cfg.to_string_lossy().into(),
                "--token-file".into(),
                token_file.to_string_lossy().into(),
            ],
            log: sdir.join("engine.log"),
            child: None,
            starts: 0,
            kills: 0,
            crashes: Vec::new(),
        },
        token_file,
        client: None,
    }
}

// ---------------------------------------------------------------- traffic

fn send_one(rng: &mut Rng, st: &mut Station, from: usize, peer: &str, n: u64) -> Option<Item> {
    let pick = rng.unit();
    if pick < 0.6 {
        let body = format!(
            "soak {n} from {} {}",
            st.call,
            "x".repeat(rng.range(0, 120) as usize)
        );
        let v = st.call(
            "chat.send",
            json!({ "portId": "net", "dst": peer, "body": body }),
        )?;
        return Some(Item {
            kind: "chat",
            from,
            id: v["id"].to_string(),
            tag: body,
        });
    }
    if pick < 0.85 {
        let d = st.call(
            "messages.createDraft",
            json!({ "formId": "ICS213_US_OS", "dst": peer,
                    "fields": { "subject": format!("soak {n}"), "message": "x".repeat(rng.range(10, 1500) as usize) } }),
        )?;
        let id = d["id"].as_str()?.to_string();
        let mid = d["mid"].as_str()?.to_string();
        st.call("messages.send", json!({ "id": id, "portId": "net" }))?;
        return Some(Item {
            kind: "message",
            from,
            id,
            tag: mid,
        });
    }
    let size = rng.range(500, 20_000) as usize;
    let data: Vec<u8> = (0..size).map(|_| rng.next() as u8).collect();
    let name = format!("soak-{n}-{}.bin", st.call);
    let v = st.call(
        "transfers.sendData",
        json!({ "portId": "net", "peer": peer, "name": name,
                "contentBase64": base64::engine::general_purpose::STANDARD.encode(&data) }),
    )?;
    Some(Item {
        kind: "file",
        from,
        id: v["id"].as_str()?.to_string(),
        tag: name,
    })
}

// ---------------------------------------------------------------- audit

#[derive(Default)]
struct Audit {
    failures: Vec<String>,
    counts: HashMap<String, u64>,
}

impl Audit {
    fn fail(&mut self, m: String) {
        if self.failures.len() < 200 {
            say!("FAIL {m}");
        }
        self.failures.push(m);
    }
    fn count(&mut self, k: &str) {
        *self.counts.entry(k.into()).or_default() += 1;
    }
}

fn audit(stations: &mut [Station], items: &[Item]) -> Audit {
    let mut a = Audit::default();
    let mut chats = Vec::new();
    let mut msgs = Vec::new();
    let mut xfers = Vec::new();
    for st in stations.iter_mut() {
        let c = st
            .call(
                "chat.history",
                json!({ "portId": "net", "limit": 1_000_000 }),
            )
            .unwrap_or_else(|| die(&format!("{}: chat.history failed", st.call)));
        let m = st
            .call(
                "messages.list",
                json!({ "folder": "all", "limit": 1_000_000 }),
            )
            .unwrap_or_else(|| die(&format!("{}: messages.list failed", st.call)));
        let t = st
            .call(
                "transfers.list",
                json!({ "includeFinished": true, "limit": 1_000_000 }),
            )
            .unwrap_or_else(|| die(&format!("{}: transfers.list failed", st.call)));
        chats.push(c.as_array().cloned().unwrap_or_default());
        msgs.push(m.as_array().cloned().unwrap_or_default());
        xfers.push(t.as_array().cloned().unwrap_or_default());
    }
    for (i, st) in stations.iter().enumerate() {
        for l in &chats[i] {
            if l["direction"] == "out" && l["txState"] == "queued" {
                a.fail(format!("{}: chat line {} still queued", st.call, l["id"]));
            }
        }
        for m in &msgs[i] {
            if m["state"] == "queued" || m["state"] == "sending" {
                a.fail(format!(
                    "{}: message {} still {}",
                    st.call, m["id"], m["state"]
                ));
            }
        }
        for t in &xfers[i] {
            let s = t["state"].as_str().unwrap_or_default();
            if !matches!(s, "done" | "failed" | "cancelled") {
                a.fail(format!("{}: transfer {} still {s}", st.call, t["id"]));
            }
        }
    }
    for it in items {
        let to = 1 - it.from;
        let from_call = stations[it.from].call;
        match it.kind {
            "chat" => {
                let mine = chats[it.from]
                    .iter()
                    .find(|l| l["id"] == it.id.parse::<i64>().unwrap_or(-1));
                let Some(l) = mine else {
                    a.fail(format!(
                        "{from_call}: accepted chat line {} is not in its database",
                        it.id
                    ));
                    continue;
                };
                a.count(&format!("chat {}", l["txState"].as_str().unwrap_or("?")));
                let copies = chats[to]
                    .iter()
                    .filter(|r| r["direction"] == "in" && r["body"] == it.tag.as_str())
                    .count();
                match copies {
                    0 => a.count("chat not received"),
                    1 => a.count("chat received"),
                    _ => a.count("chat received more than once"),
                }
            }
            "message" => {
                let mine = msgs[it.from].iter().find(|m| m["id"] == it.id.as_str());
                let Some(m) = mine else {
                    a.fail(format!(
                        "{from_call}: accepted message {} is not in its database",
                        it.id
                    ));
                    continue;
                };
                let state = m["state"].as_str().unwrap_or("?").to_string();
                a.count(&format!("message {state}"));
                let copies = msgs[to]
                    .iter()
                    .filter(|r| r["mid"] == it.tag.as_str() && r["state"] == "received")
                    .count();
                if copies > 1 {
                    a.fail(format!(
                        "{}: message {} received {copies} times",
                        stations[to].call, it.tag
                    ));
                }
                if state == "handed_off" && copies == 0 {
                    a.fail(format!(
                        "{from_call}: message {} handed off, but {} does not have it",
                        it.tag, stations[to].call
                    ));
                }
                if copies == 1 {
                    a.count("message received");
                }
            }
            _ => {
                let mine = xfers[it.from].iter().find(|t| t["id"] == it.id.as_str());
                let Some(t) = mine else {
                    a.fail(format!(
                        "{from_call}: accepted transfer {} is not in its database",
                        it.id
                    ));
                    continue;
                };
                let state = t["state"].as_str().unwrap_or("?").to_string();
                a.count(&format!("file {state}"));
                let got = xfers[to].iter().any(|r| {
                    r["direction"] == "receive"
                        && r["filename"] == it.tag.as_str()
                        && r["state"] == "done"
                });
                if state == "done" && !got {
                    a.fail(format!(
                        "{from_call}: file {} done, but {} has no finished copy",
                        it.tag, stations[to].call
                    ));
                }
            }
        }
    }
    a
}

// ---------------------------------------------------------------- main

fn main() {
    let o = opts();
    std::fs::create_dir_all(&o.dir).unwrap_or_else(|e| die(&e.to_string()));
    let mut rng = Rng(o.seed);
    say!(
        "soak: {:.1} h, seed {}, kill every ~{} s, link fault every ~{} s, folder {}",
        o.run.as_secs_f64() / 3600.0,
        o.seed,
        o.kill_mean,
        o.fault_mean,
        o.dir.display()
    );

    let rfd_port = free_port();
    let mut rfd = Proc {
        name: "aetherdv-rfd",
        cmd: vec![
            o.bin.join("aetherdv-rfd").to_string_lossy().into(),
            "--listen".into(),
            format!("127.0.0.1:{rfd_port}"),
        ],
        log: o.dir.join("rfd.log"),
        child: None,
        starts: 0,
        kills: 0,
        crashes: Vec::new(),
    };
    rfd.start();
    let (pa, pb) = (free_port(), free_port());
    let proxies = [Proxy::start(pa, rfd_port), Proxy::start(pb, rfd_port)];
    let mut st = [
        station(&o.dir, "N0SOAK", "a", pa, &o.bin),
        station(&o.dir, "N1SOAK", "b", pb, &o.bin),
    ];
    for s in st.iter_mut() {
        s.proc.start();
    }
    std::thread::sleep(Duration::from_secs(3));

    let ledger_path = o.dir.join("ledger.jsonl");
    let mut ledger = std::fs::File::create(&ledger_path).unwrap_or_else(|e| die(&e.to_string()));
    let mut items: Vec<Item> = Vec::new();
    let start = Instant::now();
    let end = start + o.run;
    let mut next_send = Instant::now();
    let mut next_kill = Instant::now() + rng.exp(o.kill_mean);
    let mut next_fault = Instant::now() + rng.exp(o.fault_mean);
    let mut restart: Vec<(Instant, usize)> = Vec::new(); // 0, 1: stations; 2: rfd
    let (mut drops, mut stalls) = (0u32, 0u32);
    let mut refused = 0u64;
    let mut n = 0u64;
    let mut last_report = Instant::now();

    while Instant::now() < end {
        let now = Instant::now();
        for s in st.iter_mut() {
            s.proc.check();
        }
        rfd.check();
        restart.retain(|&(at, who)| {
            if now < at {
                return true;
            }
            match who {
                2 => rfd.start(),
                i => st[i].proc.start(),
            }
            false
        });
        if now >= next_kill {
            let who = match rng.unit() {
                x if x < 0.45 => 0,
                x if x < 0.9 => 1,
                _ => 2,
            };
            let down = Duration::from_secs(rng.range(1, 10));
            match who {
                2 => {
                    if rfd.up() {
                        rfd.kill();
                        say!("kill aetherdv-rfd, back in {} s", down.as_secs());
                    }
                }
                i => {
                    if st[i].proc.up() {
                        st[i].proc.kill();
                        st[i].client = None;
                        say!("kill {}, back in {} s", st[i].call, down.as_secs());
                    }
                }
            }
            if !restart.iter().any(|&(_, w)| w == who) {
                restart.push((now + down, who));
            }
            next_kill = now + rng.exp(o.kill_mean);
        }
        if now >= next_fault {
            let p = rng.range(0, 1) as usize;
            if rng.unit() < 0.6 {
                proxies[p].drop_all();
                drops += 1;
                say!("link fault: {} connection dropped", st[p].call);
            } else {
                let d = Duration::from_secs(rng.range(20, 150));
                proxies[p].stall(d);
                stalls += 1;
                say!(
                    "link fault: {} path stalled for {} s",
                    st[p].call,
                    d.as_secs()
                );
            }
            next_fault = now + rng.exp(o.fault_mean);
        }
        if now >= next_send {
            let from = rng.range(0, 1) as usize;
            let peer = st[1 - from].call;
            n += 1;
            match send_one(&mut rng, &mut st[from], from, peer, n) {
                Some(it) => {
                    let _ = writeln!(
                        ledger,
                        "{}",
                        json!({ "at": unix_ms(), "kind": it.kind, "from": st[from].call, "id": it.id, "tag": it.tag })
                    );
                    items.push(it);
                }
                None => refused += 1,
            }
            next_send = now + Duration::from_millis(rng.range(1_500, 8_000));
        }
        if last_report.elapsed() > Duration::from_secs(600) {
            last_report = Instant::now();
            say!(
                "progress: {:.1} h of {:.1}, {} items accepted, {} not accepted (engine down), kills {}/{}/{}",
                start.elapsed().as_secs_f64() / 3600.0,
                o.run.as_secs_f64() / 3600.0,
                items.len(),
                refused,
                st[0].proc.kills,
                st[1].proc.kills,
                rfd.kills
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // Settle: everything up, no faults, no new traffic.
    say!(
        "faults and traffic stopped; settling for {} s",
        o.settle.as_secs()
    );
    for (_, who) in restart.drain(..) {
        match who {
            2 => rfd.start(),
            i => st[i].proc.start(),
        }
    }
    for p in &proxies {
        p.stall(Duration::ZERO);
    }
    let settle_end = Instant::now() + o.settle;
    while Instant::now() < settle_end {
        for s in st.iter_mut() {
            s.proc.check();
        }
        rfd.check();
        std::thread::sleep(Duration::from_secs(1));
    }

    let mut a = audit(&mut st, &items);
    for s in st.iter_mut() {
        s.client = None;
        s.proc.kill();
        s.proc.kills -= 1; // the final stop is not a fault
        for c in s.proc.crashes.clone() {
            a.fail(c);
        }
        match aether_store::Store::open(Some(&s.db)).and_then(|db| db.integrity_check()) {
            Ok(r) if r == ["ok"] => {}
            Ok(r) => a.fail(format!("{}: integrity check: {}", s.call, r.join("; "))),
            Err(e) => a.fail(format!("{}: database: {e}", s.call)),
        }
    }
    for c in rfd.crashes.clone() {
        a.fail(c);
    }
    rfd.kill();
    for p in &proxies {
        p.stop.store(true, Ordering::Relaxed);
    }

    let mut kinds: HashMap<&str, u64> = HashMap::new();
    for it in &items {
        *kinds.entry(it.kind).or_default() += 1;
    }
    let calls: HashSet<&str> = st.iter().map(|s| s.call).collect();
    let report = json!({
        "ok": a.failures.is_empty(),
        "seed": o.seed,
        "hours": start.elapsed().as_secs_f64() / 3600.0 - o.settle.as_secs_f64() / 3600.0,
        "settleS": o.settle.as_secs(),
        "stations": calls,
        "accepted": kinds,
        "notAccepted": refused,
        "kills": { "N0SOAK": st[0].proc.kills, "N1SOAK": st[1].proc.kills, "aetherdv-rfd": rfd.kills },
        "linkFaults": { "drops": drops, "stalls": stalls },
        "outcomes": a.counts,
        "failures": a.failures,
    });
    let out = o.dir.join("report.json");
    let _ = std::fs::write(
        &out,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    say!(
        "{}: report in {}",
        if a.failures.is_empty() {
            "PASS"
        } else {
            "FAIL"
        },
        out.display()
    );
    std::process::exit(if a.failures.is_empty() { 0 } else { 1 });
}
