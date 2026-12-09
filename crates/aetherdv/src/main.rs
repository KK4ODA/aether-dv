//! `aetherdv --config aether.toml [--token-file PATH] [--api-listen ADDR]`
//!
//! Starts the engine, its ports and the local API, writes the API token to
//! the token file (mode 0600 on Unix) and runs until Ctrl-C / SIGTERM.
//! `--token-file` and `--api-listen` override the configuration; the desktop
//! app uses them when it starts the bundled engine.

use std::path::PathBuf;

use aetherdv::config::Config;

fn usage() -> ! {
    eprintln!("usage: aetherdv --config FILE [--token-file PATH] [--api-listen ADDR]");
    std::process::exit(2)
}

fn write_token(path: &PathBuf, token: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(token.as_bytes())
    }
    #[cfg(not(unix))]
    std::fs::write(path, token)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_target(false).init();
    let mut args = std::env::args().skip(1);
    let mut cfg_path = None;
    let mut token_override = None;
    let mut api_override = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" | "-c" => cfg_path = args.next(),
            "--token-file" => token_override = args.next().map(PathBuf::from),
            "--api-listen" => api_override = args.next(),
            "--version" | "-V" => {
                println!("aetherdv {}", aetherdv::station::VERSION);
                return;
            }
            _ => usage(),
        }
    }
    let cfg_path = cfg_path.unwrap_or_else(|| usage());
    let text = std::fs::read_to_string(&cfg_path).unwrap_or_else(|e| {
        eprintln!("cannot read {cfg_path}: {e}");
        std::process::exit(1)
    });
    let mut cfg = Config::parse(&text).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    cfg.source = Some(std::path::absolute(&cfg_path).unwrap_or_else(|_| PathBuf::from(&cfg_path)));
    if let Some(t) = token_override {
        cfg.token_file = Some(t);
    }
    if let Some(a) = api_override {
        cfg.api_listen = a;
    }
    let token_path = cfg.token_file.clone().unwrap_or_else(|| match &cfg.db {
        Some(db) => db.with_file_name("aetherdv.token"),
        None => std::env::temp_dir().join("aetherdv.token"),
    });
    let engine = aetherdv::engine::start(&cfg).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let token = aetherdv::new_token();
    if let Err(e) = write_token(&token_path, &token) {
        eprintln!("cannot write token file {}: {e}", token_path.display());
        std::process::exit(1)
    }
    let addr = aetherdv::api::serve(&cfg.api_listen, token, engine)
        .await
        .unwrap_or_else(|e| {
            eprintln!("cannot listen on {}: {e}", cfg.api_listen);
            std::process::exit(1)
        });
    tracing::info!(
        "aetherdv {} for {}: API ws://{addr} (token in {})",
        aetherdv::station::VERSION,
        cfg.callsign,
        token_path.display()
    );
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}
