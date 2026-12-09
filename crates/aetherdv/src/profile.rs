//! Configuration profiles (design note 14 §1): the `.toml` files the engine
//! starts from, listed, read and written for the app's editor.
//!
//! A profile is read as JSON with the file's own keys, and written back from
//! JSON into the file with `toml_edit`, so comments and layout the editor
//! did not change are kept. Nothing is written that [`Config::parse`]
//! refuses.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::config::Config;

/// Where profiles live unless the operator opens one elsewhere:
/// `Documents/Aether DV/Profiles`.
pub fn default_dir() -> PathBuf {
    dirs::document_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Aether DV")
        .join("Profiles")
}

/// The profiles in `dir`, newest first: path, name, call sign and port
/// count (or the reason a file does not parse).
pub fn list(dir: &Path) -> Result<Vec<Value>, String> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut out: Vec<(i64, Value)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("toml") || !path.is_file() {
            continue;
        }
        let modified = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (callsign, ports, problem) = match Config::parse(&text) {
            Ok(c) => (Some(c.callsign), c.ports.len(), None),
            Err(e) => (None, 0, Some(e.to_string())),
        };
        out.push((
            modified,
            json!({
                "path": path, "name": stem(&path), "callsign": callsign, "ports": ports,
                "modified": modified, "problem": problem,
            }),
        ));
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.0));
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A profile as JSON: `{path, name, config}`, where `config` has the file's
/// keys (snake_case, `port` a list of tables). `problem` says why the
/// engine would refuse it, if it would.
pub fn read(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let config = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    let problem = Config::parse(&text).err().map(|e| e.to_string());
    Ok(json!({ "path": path, "name": stem(path), "config": config, "problem": problem }))
}

/// The file's text with `config` applied: keys it lacks are removed, the
/// rest set, comments and layout kept where the keys stay.
pub fn render(existing: &str, config: &Value) -> Result<String, String> {
    let Value::Object(map) = config else {
        return Err("a profile is an object".into());
    };
    let mut doc: DocumentMut = existing
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    apply_table(doc.as_table_mut(), map)?;
    let text = doc.to_string();
    Config::parse(&text).map_err(|e| e.to_string())?;
    Ok(text)
}

/// Write `config` to `path`, keeping what the file already says where it
/// can. Creates the file (and its folder) if it does not exist. Returns
/// the profile as [`read`] gives it.
pub fn write(path: &Path, config: &Value) -> Result<Value, String> {
    let existing = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let text = render(&existing, config)?;
    save_text(path, &text)?;
    read(path)
}

/// The profile's text with its ratflector ports replaced by `entries`
/// (`[[port]]` tables as JSON): a ratflector still listed keeps its place,
/// a new one goes after the last port, and the other ports are untouched.
pub fn set_ratflectors(text: &str, entries: &[Value]) -> Result<String, String> {
    let doc: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut config = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    let old = config["port"].as_array().cloned().unwrap_or_default();
    let name = |v: &Value| v["name"].as_str().map(str::to_string);
    let mut ports = Vec::new();
    for p in old {
        if p["kind"] != "ratflector" {
            ports.push(p);
        } else if let Some(e) = entries.iter().find(|e| name(e) == name(&p)) {
            ports.push(e.clone());
        }
    }
    for e in entries {
        if !ports
            .iter()
            .any(|p| p["kind"] == "ratflector" && name(p) == name(e))
        {
            ports.push(e.clone());
        }
    }
    config["port"] = Value::Array(ports);
    render(text, &config)
}

/// Write `text` through a temporary file beside `path`, so a crash
/// leaves the old profile or the new one, never half of one.
pub fn save_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("toml.saving");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The path of profile `name` beside `path` (or in `dir`). The name is a
/// file name without `.toml`: no folders, nothing a file system refuses.
pub fn sibling(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let bad = name.is_empty()
        || name.len() > 80
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c));
    if bad {
        return Err(format!(
            "\"{name}\" cannot be a profile name: use letters, digits, spaces, - and _"
        ));
    }
    Ok(dir.join(format!("{name}.toml")))
}

fn dir_of(path: &Path) -> PathBuf {
    path.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Rename the profile at `path` to `name` in the same folder.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let to = sibling(&dir_of(path), name)?;
    if to.exists() {
        return Err(format!("a profile named {name} is already there"));
    }
    std::fs::rename(path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(to)
}

/// Copy the profile at `path` to `name` in the same folder.
pub fn duplicate(path: &Path, name: &str) -> Result<PathBuf, String> {
    let to = sibling(&dir_of(path), name)?;
    if to.exists() {
        return Err(format!("a profile named {name} is already there"));
    }
    std::fs::copy(path, &to).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(to)
}

// ---- JSON into a toml_edit document ------------------------------------

fn apply_table(t: &mut Table, map: &Map<String, Value>) -> Result<(), String> {
    let gone: Vec<String> = t
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !matches!(map.get(k), Some(v) if !v.is_null()))
        .collect();
    for k in gone {
        t.remove(&k);
    }
    for (k, v) in map {
        match v {
            Value::Null => {}
            Value::Object(m) => {
                if !t.get(k).is_some_and(Item::is_table) {
                    let mut new = Table::new();
                    new.set_implicit(false);
                    t.insert(k, Item::Table(new));
                }
                let sub = t[k.as_str()].as_table_mut().expect("table just made");
                apply_table(sub, m)?;
            }
            Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_object) => {
                if !t.get(k).is_some_and(Item::is_array_of_tables) {
                    t.insert(k, Item::ArrayOfTables(ArrayOfTables::new()));
                }
                let arr = t[k.as_str()]
                    .as_array_of_tables_mut()
                    .expect("array just made");
                while arr.len() > a.len() {
                    arr.remove(arr.len() - 1);
                }
                for (i, item) in a.iter().enumerate() {
                    let Value::Object(m) = item else {
                        unreachable!()
                    };
                    if i >= arr.len() {
                        arr.push(Table::new());
                    }
                    apply_table(arr.get_mut(i).expect("index checked"), m)?;
                }
            }
            scalar => {
                let new = to_value(scalar).map_err(|e| format!("{k}: {e}"))?;
                match t.get_mut(k).and_then(Item::as_value_mut) {
                    Some(old) if !same(old, &new) => {
                        let decor = old.decor().clone();
                        *old = new;
                        *old.decor_mut() = decor;
                    }
                    Some(_) => {}
                    None => {
                        t.insert(k, Item::Value(new));
                    }
                }
            }
        }
    }
    Ok(())
}

fn same(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
    a.to_string().trim() == b.to_string().trim()
}

fn to_value(v: &Value) -> Result<toml_edit::Value, String> {
    Ok(match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.into(),
            (None, Some(f)) => f.into(),
            _ => return Err(format!("{n} is out of range")),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => {
            let mut arr = toml_edit::Array::new();
            for x in a {
                arr.push(to_value(x)?);
            }
            toml_edit::Value::Array(arr)
        }
        Value::Object(m) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in m {
                if !x.is_null() {
                    t.insert(k, to_value(x)?);
                }
            }
            toml_edit::Value::InlineTable(t)
        }
        Value::Null => return Err("no value".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"# KK4ODA's bench station
callsign = "KK4ODA"   # the station call sign
db = "aether.db"

# The IC-9700
[[port]]
kind = "serial"
name = "IC-9700"
path = "COM5"            # USB (B)
profile = "icom-ic9700"

[port.civ]
path = "COM6"

[[port]]
kind = "ratflector"
name = "net"
host = "192.168.1.20"
"#;

    fn as_json(text: &str) -> Value {
        serde_json::to_value(toml::from_str::<toml::Table>(text).unwrap()).unwrap()
    }

    #[test]
    fn an_unchanged_profile_is_written_back_byte_for_byte() {
        assert_eq!(render(FILE, &as_json(FILE)).unwrap(), FILE);
    }

    #[test]
    fn changes_keep_the_comments_around_them() {
        let mut j = as_json(FILE);
        j["port"][0]["path"] = json!("COM7");
        j["port"][1]["tcp_port"] = json!(9001);
        j["receipt_wait_s"] = json!(30);
        let out = render(FILE, &j).unwrap();
        assert!(
            out.contains("path = \"COM7\"            # USB (B)"),
            "{out}"
        );
        assert!(out.contains("# KK4ODA's bench station"));
        assert!(out.contains("# The IC-9700"));
        assert!(out.contains("tcp_port = 9001"));
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.receipt_wait_s, 30);
    }

    #[test]
    fn ports_and_tables_can_be_removed_and_added() {
        let mut j = as_json(FILE);
        j["port"].as_array_mut().unwrap().remove(0);
        j["position"] = json!({ "lat": 34.1, "lon": -84.2 });
        let out = render(FILE, &j).unwrap();
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.ports.len(), 1);
        assert_eq!(c.ports[0].name(), "net");
        assert!(!out.contains("COM6"), "{out}");
        assert_eq!(c.position.unwrap().lat, 34.1);
        // A new profile from nothing.
        let out = render("", &json!({ "callsign": "w4drs", "port": [] })).unwrap();
        assert_eq!(Config::parse(&out).unwrap().callsign, "W4DRS");
    }

    #[test]
    fn a_profile_the_engine_would_refuse_is_not_written() {
        let mut j = as_json(FILE);
        j["callsign"] = json!("X");
        assert!(render(FILE, &j).unwrap_err().contains("callsign"));
        j = as_json(FILE);
        j["port"][1]["name"] = json!("IC-9700");
        assert!(render(FILE, &j).unwrap_err().contains("unique"));
    }

    /// What the Station editor writes for each new port kind (checked in
    /// Chromium) is a profile the engine accepts.
    #[test]
    fn the_editors_new_port_kinds_parse() {
        let j = json!({
            "callsign": "KK4ODA",
            "port": [
                { "kind": "packet", "name": "FM", "protocol": "agwpe", "host": "127.0.0.1", "tcp_port": 8000, "repeater": true },
                { "kind": "rpmi", "name": "HF", "modem": "vara-fm", "listen": false },
                { "kind": "text", "name": "MT63", "modem": "fldigi", "mode": "MT63-1KS" },
                { "kind": "ratflector", "name": "net", "host": "h", "tcp_port": 9000, "disabled": true },
            ],
        });
        let out = render("", &j).unwrap();
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.ports.len(), 4);
    }

    #[test]
    fn files_are_listed_renamed_and_duplicated() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bench.toml");
        save_text(&p, FILE).unwrap();
        std::fs::write(d.path().join("broken.toml"), "callsign = ").unwrap();
        std::fs::write(d.path().join("notes.txt"), "x").unwrap();
        let l = list(d.path()).unwrap();
        assert_eq!(l.len(), 2);
        let bench = l.iter().find(|x| x["name"] == "bench").unwrap();
        assert_eq!(
            (bench["callsign"].as_str(), bench["ports"].as_u64()),
            (Some("KK4ODA"), Some(2))
        );
        assert!(l
            .iter()
            .any(|x| x["name"] == "broken" && x["problem"].is_string()));
        let copy = duplicate(&p, "field day").unwrap();
        assert!(copy.ends_with("field day.toml"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), FILE);
        assert!(duplicate(&p, "field day").is_err());
        assert!(rename(&p, "../escape").is_err());
        let moved = rename(&p, "home").unwrap();
        assert!(moved.exists() && !p.exists());
        assert_eq!(read(&moved).unwrap()["config"]["callsign"], "KK4ODA");
        assert!(list(&d.path().join("missing")).unwrap().is_empty());
    }
}
