// Aether DV desktop shell. The UI talks to the engine (aetherdv) over its
// local API; the shell never owns serial ports itself (ADR-0001). Its
// native jobs: find (or start) the engine, update the app, and download
// and serve offline maps (maps.rs).
//
// Updates: checked on request (the UI also checks once at start-up),
// installed only when the operator clicks Install. Every package is
// verified against the public key built into the app, and the signature
// must carry the version the update feed announces (no downgrades).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod maps;

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(serde::Serialize)]
struct Endpoint {
    api: String,
    token: String,
}

#[derive(Default)]
struct Shell {
    /// The engine this app started, if any (stopped when the app exits).
    engine: Mutex<Option<Child>>,
    /// The update found by the last check.
    pending: Mutex<Option<Update>>,
    /// Why the engine this app started stopped by itself, shown on the
    /// connect screen until it starts again.
    exited: Mutex<Option<String>>,
}

const DEFAULT_API: &str = "127.0.0.1:7373";

fn loopback_only(api: &str) -> Result<(), String> {
    let host = api.rsplit_once(':').map(|(h, _)| h).unwrap_or("");
    if matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        Ok(())
    } else {
        Err("The engine address must be on this computer (127.0.0.1, localhost or [::1]).".into())
    }
}

fn read_token(path: &std::path::Path) -> Option<String> {
    if path.extension().and_then(|e| e.to_str()) != Some("token") {
        return None;
    }
    let m = std::fs::metadata(path).ok()?;
    if m.len() > 256 {
        return None;
    }
    std::fs::read_to_string(path)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// The last lines of the engine's console log, colour codes removed.
fn log_tail(path: &std::path::Path, lines: usize) -> String {
    let out = std::fs::read_to_string(path).unwrap_or_default();
    let mut plain = String::with_capacity(out.len());
    let mut chars = out.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... final byte in @..~
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) && c != '[' {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    let tail: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("note: run with"))
        .rev()
        .take(lines)
        .collect();
    tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
}

/// If the engine this app started has exited, forget it, remove its stale
/// token and keep the reason for the connect screen.
fn reap_engine(app: &tauri::AppHandle, state: &Shell) {
    let Ok(mut guard) = state.engine.lock() else {
        return;
    };
    let Some(Ok(Some(status))) = guard.as_mut().map(|c| c.try_wait()) else {
        return;
    };
    *guard = None;
    let Ok(token) = app_token_file(app) else {
        return;
    };
    let _ = std::fs::remove_file(&token);
    let log = token.with_file_name("aetherdv-console.log");
    let msg = format!(
        "The engine stopped ({status}): {}. Its output is in {}. Start it again below.",
        log_tail(&log, 3),
        log.display()
    );
    if let Ok(mut e) = state.exited.lock() {
        *e = Some(msg);
    }
}

/// Token file used for an engine this app starts.
fn app_token_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("no app data directory: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir.join("aetherdv.token"))
}

/// The engine's API address (loopback only) and access token. The token is
/// read from, in order: the engine this app started, the file the user
/// chose, `AETHERDV_TOKEN_FILE`, and `aetherdv.token` in the temp directory
/// (aetherdv's default without a database). Only small `*.token` files.
#[tauri::command]
fn engine_endpoint(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shell>,
    token_file: Option<String>,
    api: Option<String>,
) -> Result<Endpoint, String> {
    let api = api
        .filter(|a| !a.trim().is_empty())
        .or_else(|| std::env::var("AETHERDV_API").ok())
        .unwrap_or_else(|| DEFAULT_API.into());
    loopback_only(&api)?;
    reap_engine(&app, &state);
    let ours = state.engine.lock().map(|e| e.is_some()).unwrap_or(false);
    let candidates: Vec<PathBuf> = ours
        .then(|| app_token_file(&app).ok())
        .flatten()
        .into_iter()
        .chain(
            token_file
                .filter(|t| !t.trim().is_empty())
                .map(|t| PathBuf::from(t.trim())),
        )
        .chain(std::env::var_os("AETHERDV_TOKEN_FILE").map(PathBuf::from))
        .chain([std::env::temp_dir().join("aetherdv.token")])
        .collect();
    for path in &candidates {
        if let Some(token) = read_token(path) {
            return Ok(Endpoint { api, token });
        }
    }
    if let Some(msg) = state.exited.lock().ok().and_then(|e| e.clone()) {
        return Err(msg);
    }
    Err(format!(
        "No engine token found (looked at {}). Start the engine below, or enter the path of a running engine's aetherdv.token file.",
        candidates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
    ))
}

/// The engine binary shipped inside this app, if present.
fn bundled_engine() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let p = dir.join(format!("aetherdv{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

/// Start the bundled engine with the operator's configuration file. Its
/// token goes to the app data directory; its console output to
/// `aetherdv-console.log` there (the previous run's in
/// `aetherdv-console.prev.log`). Relative paths in the configuration are
/// relative to the configuration file.
#[tauri::command]
fn engine_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shell>,
    config: String,
    api: Option<String>,
) -> Result<Endpoint, String> {
    let api = api
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API.into());
    loopback_only(&api)?;
    let exe = bundled_engine().ok_or("This installation has no bundled engine (aetherdv).")?;
    let config = PathBuf::from(config.trim());
    if !config.is_file() {
        return Err(format!("{} is not a file", config.display()));
    }
    let mut guard = state.engine.lock().map_err(|_| "engine state poisoned")?;
    if let Some(child) = guard.as_mut() {
        if child.try_wait().ok().flatten().is_none() {
            return Err("The engine started by this app is already running.".into());
        }
    }
    let token = app_token_file(&app)?;
    let _ = std::fs::remove_file(&token);
    let log_path = token.with_file_name("aetherdv-console.log");
    // Keep the previous run's output: it holds the error if that run crashed.
    let _ = std::fs::rename(&log_path, token.with_file_name("aetherdv-console.prev.log"));
    if let Ok(mut e) = state.exited.lock() {
        *e = None;
    }
    let log =
        std::fs::File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let mut cmd = Command::new(&exe);
    cmd.arg("--config")
        .arg(&config)
        .arg("--token-file")
        .arg(&token)
        .arg("--api-listen")
        .arg(&api)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    if let Some(dir) = config.parent().filter(|d| !d.as_os_str().is_empty()) {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(t) = read_token(&token) {
            *guard = Some(child);
            return Ok(Endpoint { api, token: t });
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "The engine stopped ({status}): {}",
                log_tail(&log_path, 5)
            ));
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            return Err(format!(
                "The engine did not start within 10 s; see {}",
                log_path.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---- profiles (design note 14 §1) ------------------------------------------

/// The folder profiles are kept in unless the operator chooses another.
#[tauri::command]
fn profiles_dir() -> String {
    aetherdv::profile::default_dir().display().to_string()
}

/// The profiles in `dir` (default: [`profiles_dir`]), newest first.
#[tauri::command]
fn profiles_list(dir: Option<String>) -> Result<serde_json::Value, String> {
    let dir = dir
        .filter(|d| !d.trim().is_empty())
        .map(|d| PathBuf::from(d.trim()))
        .unwrap_or_else(aetherdv::profile::default_dir);
    Ok(serde_json::json!({ "dir": dir, "profiles": aetherdv::profile::list(&dir)? }))
}

fn toml_path(path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path.trim());
    if p.extension().and_then(|x| x.to_str()) != Some("toml") {
        return Err(format!("{} is not a profile (.toml file)", p.display()));
    }
    Ok(p)
}

/// One profile, as its keys in JSON.
#[tauri::command]
fn profile_read(path: String) -> Result<serde_json::Value, String> {
    aetherdv::profile::read(&toml_path(&path)?)
}

/// Save `config` to the profile at `path`, keeping the file's comments.
/// Refused, with the engine's reason, if the engine would refuse it.
#[tauri::command]
fn profile_write(path: String, config: serde_json::Value) -> Result<serde_json::Value, String> {
    aetherdv::profile::write(&toml_path(&path)?, &config)
}

/// A new profile named `name` in `dir`; refused if one of that name exists.
#[tauri::command]
fn profile_create(
    dir: Option<String>,
    name: String,
    config: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let dir = dir
        .filter(|d| !d.trim().is_empty())
        .map(|d| PathBuf::from(d.trim()))
        .unwrap_or_else(aetherdv::profile::default_dir);
    let path = aetherdv::profile::sibling(&dir, &name)?;
    if path.exists() {
        return Err(format!("a profile named {} is already there", name.trim()));
    }
    aetherdv::profile::write(&path, &config)
}

#[tauri::command]
fn profile_rename(path: String, name: String) -> Result<String, String> {
    aetherdv::profile::rename(&toml_path(&path)?, &name).map(|p| p.display().to_string())
}

#[tauri::command]
fn profile_duplicate(path: String, name: String) -> Result<String, String> {
    aetherdv::profile::duplicate(&toml_path(&path)?, &name).map(|p| p.display().to_string())
}

/// Stop the engine this app started, so it can start with another
/// configuration (the operator switches radios).
#[tauri::command]
fn engine_stop(app: tauri::AppHandle, state: tauri::State<'_, Shell>) -> Result<(), String> {
    stop_engine(&state);
    // A stale token would point the app at an engine that is gone.
    if let Ok(token) = app_token_file(&app) {
        let _ = std::fs::remove_file(token);
    }
    Ok(())
}

fn stop_engine(state: &Shell) {
    if let Ok(mut g) = state.engine.lock() {
        if let Some(mut c) = g.take() {
            // The store is WAL + synchronous=FULL: a hard stop loses nothing
            // that was acknowledged (ADR-0007).
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Open an https link (radio setup guides) in the system browser, so the
/// app window itself never navigates away.
#[tauri::command]
fn open_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://")
        .ok_or("Only https links can be opened.")?;
    if rest.is_empty() || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Not a valid link.".into());
    }
    app.opener()
        .open_url(u, None::<&str>)
        .map_err(|e| format!("Could not open the link: {e}"))
}

/// Show a test or support bundle the engine wrote, in the system file
/// manager. Only those file names, only existing files.
#[tauri::command]
fn reveal_bundle(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let p = std::path::PathBuf::from(&path);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ours = (name.starts_with("aether-test-") && name.ends_with(".tar.gz"))
        || (name.starts_with("aether-support-") && name.ends_with(".tar"));
    if !p.is_absolute() || !ours || !p.is_file() {
        return Err("Not a bundle written by Aether DV.".into());
    }
    app.opener()
        .reveal_item_in_dir(&p)
        .map_err(|e| format!("Could not show the file: {e}"))
}

/// Show a received file in the system file manager (selects it; never
/// opens or runs it). Only existing files with an absolute path.
#[tauri::command]
fn reveal_file(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let p = std::path::PathBuf::from(&path);
    if !p.is_absolute() || !p.is_file() {
        return Err("That file is no longer there.".into());
    }
    app.opener()
        .reveal_item_in_dir(&p)
        .map_err(|e| format!("Could not show the file: {e}"))
}

/// Open a folder (the received-files folder) in the system file manager.
/// Directories only, so nothing is ever executed.
#[tauri::command]
fn open_folder(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let p = std::path::PathBuf::from(&path);
    if !p.is_absolute() {
        return Err("Not a folder on this computer.".into());
    }
    std::fs::create_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    if !p.is_dir() {
        return Err("Not a folder.".into());
    }
    app.opener()
        .open_path(p.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("Could not open the folder: {e}"))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    /// This build can verify updates (it carries the release public key).
    updates_configured: bool,
    bundled_engine: bool,
    engine_started_here: bool,
}

fn updates_configured(app: &tauri::AppHandle) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .is_some_and(|k| !k.trim().is_empty())
}

#[tauri::command]
fn app_info(app: tauri::AppHandle, state: tauri::State<'_, Shell>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        updates_configured: updates_configured(&app),
        bundled_engine: bundled_engine().is_some(),
        engine_started_here: state.engine.lock().map(|e| e.is_some()).unwrap_or(false),
    }
}

#[derive(serde::Serialize)]
struct UpdateInfo {
    version: String,
    notes: Option<String>,
    date: Option<String>,
}

/// Seconds the update check may take before it is reported as failed.
const CHECK_TIMEOUT_SECS: u64 = 30;

#[tauri::command]
async fn update_check(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shell>,
) -> Result<Option<UpdateInfo>, String> {
    if !updates_configured(&app) {
        return Err(
            "This build was made without the release key, so it cannot check for updates.".into(),
        );
    }
    // The updater has no time limit of its own: a stalled request would
    // leave the check pending for ever, with nothing on screen. Only the
    // check is limited; the download that follows is larger and may be slow.
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = tokio::time::timeout(Duration::from_secs(CHECK_TIMEOUT_SECS), updater.check())
        .await
        .map_err(|_| {
            format!("Could not check for updates: no answer from the update server within {CHECK_TIMEOUT_SECS} s. Check the internet connection and try again.")
        })?
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    let info = update.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        notes: u.body.clone(),
        date: u.date.map(|d| d.to_string()),
    });
    *state.pending.lock().map_err(|_| "update state poisoned")? = update;
    Ok(info)
}

#[derive(Clone, serde::Serialize)]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

/// Download, verify and install the update found by `update_check`, then
/// restart. An engine started by this app is stopped first (an installer
/// cannot replace a running engine binary on Windows).
#[tauri::command]
async fn update_install(
    app: tauri::AppHandle,
    state: tauri::State<'_, Shell>,
) -> Result<(), String> {
    let update = state
        .pending
        .lock()
        .map_err(|_| "update state poisoned")?
        .take()
        .ok_or("No update to install; check for updates first.")?;
    let mut downloaded = 0u64;
    let bytes = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                let _ = app.emit("update-progress", Progress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| format!("Download or signature check failed: {e}"))?;
    stop_engine(&state);
    update.install(bytes).map_err(|e| {
        format!(
            "Install failed: {e}. You can download the new version from the releases page instead."
        )
    })?;
    app.restart()
}

/// Unattended update run for the end-to-end test: records the running
/// version, and if it is `AETHER_SELFTEST_FROM`, checks, installs and
/// restarts; otherwise exits.
#[cfg(feature = "selftest")]
fn selftest(app: tauri::AppHandle) {
    use std::io::Write;
    let out = std::env::var("AETHER_SELFTEST_OUT").unwrap_or_else(|_| "selftest.log".into());
    let log = move |m: String| {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&out)
        {
            let _ = writeln!(f, "{m}");
        }
    };
    let version = app.package_info().version.to_string();
    log(format!("running {version}"));
    if std::env::var("AETHER_SELFTEST_FROM").ok().as_deref() != Some(version.as_str()) {
        app.exit(0);
        return;
    }
    tauri::async_runtime::spawn(async move {
        let state = app.state::<Shell>();
        match update_check(app.clone(), state.clone()).await {
            Ok(Some(u)) => log(format!("found {}", u.version)),
            Ok(None) => {
                log("no update".into());
                app.exit(1);
                return;
            }
            Err(e) => {
                log(format!("check failed: {e}"));
                app.exit(1);
                return;
            }
        }
        if let Err(e) = update_install(app.clone(), state).await {
            log(format!("install failed: {e}"));
            app.exit(1);
        }
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .manage(Shell::default())
        .manage(maps::Maps::default())
        .setup(|_app| {
            #[cfg(feature = "selftest")]
            selftest(_app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            engine_endpoint,
            engine_start,
            engine_stop,
            profiles_dir,
            profiles_list,
            profile_read,
            profile_write,
            profile_create,
            profile_rename,
            profile_duplicate,
            open_link,
            reveal_bundle,
            reveal_file,
            open_folder,
            app_info,
            update_check,
            update_install,
            maps::maps_list,
            maps::maps_plan,
            maps::maps_download,
            maps::maps_cancel,
            maps::maps_delete,
            maps::map_tile
        ])
        .build(tauri::generate_context!())
        .expect("error while building Aether DV")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                stop_engine(&app.state::<Shell>());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_tail_shows_a_panic_without_colour_codes() {
        // The end of a 0.3.17 console log that ended in a panic.
        let log = "\u{1b}[2m2026-12-08T16:22:47.412333Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m chat line 73: receipt from KK4ODA (1 sent) \u{1b}[3mport\u{1b}[0m\u{1b}[2m=\u{1b}[0m\"TM D750\"\n\nthread 'tokio-rt-worker' (47824) panicked at crates\\aether-geo\\src\\lib.rs:556:20:\nstart byte index 993 is not a char boundary\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
        let path = std::env::temp_dir().join(format!("aether-tail-{}.log", std::process::id()));
        std::fs::write(&path, log).unwrap();
        let tail = log_tail(&path, 3);
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            tail,
            "2026-12-08T16:22:47.412333Z  INFO chat line 73: receipt from KK4ODA (1 sent) port=\"TM D750\" / thread 'tokio-rt-worker' (47824) panicked at crates\\aether-geo\\src\\lib.rs:556:20: / start byte index 993 is not a char boundary"
        );
    }
}
