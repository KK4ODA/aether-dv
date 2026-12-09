//! Ratflectors added and changed in the app (docs/ratflectors.md).
//!
//! An engine started from a profile keeps them in that file, as `[[port]]`
//! tables of kind `ratflector` (design note 14 §1.3): every ratflector in
//! it can be edited, disabled and removed in the app. Ratflectors that
//! 0.3.21 to 0.3.25 kept in the database move into the file at the first
//! start. An engine started without a file keeps them in the database's
//! settings table, and the file's own ratflectors are changed there.

use serde::Deserialize;

use super::*;
use crate::ports::{run_ratflector, RflParams};

const KEY: &str = "ratflectors";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppRatflector {
    name: String,
    host: String,
    tcp_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    /// Kept but not connected. Lists stored before 0.3.25 have no field,
    /// so every ratflector in them is enabled.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    disabled: bool,
}

/// `host:port`, with brackets around an IPv6 address.
pub(super) fn address(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn invalid(m: impl Into<String>) -> ApiError {
    ApiError::new(E_INVALID, m)
}

/// A port name: what the app shows on the port plate and in chat tabs.
fn check_name(name: &str) -> Result<(), ApiError> {
    if name.is_empty() || name.chars().count() > 24 {
        return Err(invalid("the name must be 1 to 24 characters"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
    {
        return Err(invalid(
            "the name may use letters, digits, spaces, dots, dashes and underscores",
        ));
    }
    Ok(())
}

/// A host name or IP address, without a scheme or port.
fn check_host(host: &str) -> Result<(), ApiError> {
    if host.is_empty() {
        return Err(invalid("enter the ratflector's host name or IP address"));
    }
    if host.contains("://") || host.contains('/') {
        return Err(invalid(
            "enter only the host name, without http:// or a path (for example ratflector.example.org)",
        ));
    }
    if host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return Err(invalid(
            "the host may use letters, digits, dots, dashes and (for IPv6) colons; put the port number in Port",
        ));
    }
    Ok(())
}

/// The password goes to the server on a text line, so no line breaks.
fn check_password(p: &str) -> Result<(), ApiError> {
    if p.chars().count() > 64 {
        return Err(invalid("the password must be at most 64 characters"));
    }
    if p.chars().any(char::is_control) {
        return Err(invalid("the password cannot contain line breaks or tabs"));
    }
    Ok(())
}

fn check_tcp_port(port: u16) -> Result<(), ApiError> {
    if port == 0 {
        return Err(invalid(
            "the port must be 1 to 65535 (ratflectors use 9000)",
        ));
    }
    Ok(())
}

impl AppRatflector {
    /// A ratflector `[[port]]` of the profile.
    pub(super) fn from_config(p: &PortConfig) -> Option<AppRatflector> {
        match p {
            PortConfig::Ratflector {
                name,
                host,
                tcp_port,
                password,
                disabled,
            } => Some(AppRatflector {
                name: name.clone(),
                host: host.clone(),
                tcp_port: *tcp_port,
                password: password.clone(),
                disabled: *disabled,
            }),
            PortConfig::Serial { .. } => None,
        }
    }

    /// As a `[[port]]` table of the profile, in its own keys.
    fn to_profile(&self) -> Value {
        let mut v = json!({
            "kind": "ratflector", "name": self.name, "host": self.host, "tcp_port": self.tcp_port,
        });
        if let Some(p) = &self.password {
            v["password"] = json!(p);
        }
        if self.disabled {
            v["disabled"] = json!(true);
        }
        v
    }
}

impl Engine {
    /// At start: the profile's ratflectors (`file`, with a profile) or the
    /// ones kept in the database (without one).
    pub(super) fn open_app_ratflectors(&mut self, file: Vec<AppRatflector>) {
        let stored: Vec<AppRatflector> = match self.store.setting(KEY).ok().flatten() {
            None => Vec::new(),
            Some(text) => match serde_json::from_str(&text) {
                Ok(l) => l,
                Err(e) => {
                    self.log(
                        "error",
                        None,
                        &format!("ratflectors kept in the database could not be read ({e}); none started"),
                    );
                    Vec::new()
                }
            },
        };
        let list = if self.profile_path.is_some() {
            let mut list = file;
            let mut moved = Vec::new();
            for r in stored {
                if list.iter().any(|f| f.name == r.name) || self.ports.contains_key(&r.name) {
                    self.log(
                        "warn",
                        Some(&r.name),
                        &format!("the ratflector {} kept in the database has the name of a port in the profile, so it was not moved into the profile; add it again under another name", r.name),
                    );
                } else {
                    moved.push(r.name.clone());
                    list.push(r);
                }
            }
            if !moved.is_empty() {
                self.app_rfls = list.clone();
                match self.save_app_ratflectors() {
                    Ok(()) => {
                        let _ = self.store.set_setting(KEY, "[]", unix_ms());
                        self.log(
                            "info",
                            None,
                            &format!("ratflectors moved from the database into the profile: {}", moved.join(", ")),
                        );
                    }
                    Err(e) => self.log(
                        "error",
                        None,
                        &format!("ratflectors could not be moved into the profile ({}); they stay in the database", e.message),
                    ),
                }
                self.app_rfls.clear();
            }
            list
        } else {
            stored
        };
        for r in list {
            if self.ports.contains_key(&r.name) {
                self.log(
                    "warn",
                    Some(&r.name),
                    &format!(
                        "the ratflector {} added in the app has the name of a port in the configuration file, so it was not started; remove it in Ratflectors or rename the port in the file",
                        r.name
                    ),
                );
            } else if r.disabled {
                self.log(
                    "info",
                    Some(&r.name),
                    &format!("ratflector {} is disabled, so it was not started", r.name),
                );
            } else if let Err(e) = self.open_ratflector(&r) {
                self.log("error", Some(&r.name), &e);
            }
            self.app_rfls.push(r);
        }
    }

    fn open_ratflector(&mut self, r: &AppRatflector) -> Result<(), String> {
        let row = PortRow {
            id: r.name.clone(),
            kind: "ratflector".into(),
            name: r.name.clone(),
            enabled: true,
            profile_id: None,
            device_ident: None,
            config_json: "{}".into(),
            mode_policy: "slow".into(),
        };
        self.store
            .upsert_port(&row, unix_ms())
            .map_err(|e| format!("database: {e}"))?;
        let (tx, rx) = mpsc::channel::<PortCmd>(256);
        let tap = Tap::default();
        tokio::spawn(run_ratflector(
            RflParams {
                tap: tap.clone(),
                name: r.name.clone(),
                host: r.host.clone(),
                tcp_port: r.tcp_port,
                password: r.password.clone(),
                callsign: self.xfers.callsign.clone(),
            },
            rx,
            self.evt_tx.clone(),
        ));
        self.ports.insert(
            r.name.clone(),
            PortState {
                kind: "ratflector",
                path_kind: "internet",
                state: "starting",
                detail: None,
                tx,
                tap,
                civ: None,
                radio_fast: None,
                link: None,
                piece_bytes: None,
                piece_bytes_config: None,
                link_mode: None,
                chat_sends: 0,
                address: Some(address(&r.host, r.tcp_port)),
                login: r.password.is_some(),
                from_app: true,
            },
        );
        Ok(())
    }

    /// Stop a port: end its transfers (the peer is told), fail chat lines
    /// still waiting in it, and drop it, which closes the connection.
    async fn close_port(&mut self, id: &str, why: &str) {
        let keys: Vec<u64> = self
            .xfers
            .snapshots()
            .into_iter()
            .filter(|s| s.port == id && !matches!(s.state, "done" | "failed"))
            .map(|s| s.key)
            .collect();
        for k in keys {
            if let Some(effs) = self.xfers.cancel(k) {
                self.apply_xfer(effs).await;
            }
        }
        if let Some(p) = self.ports.get(id) {
            let _ = p.tap.stop();
        }
        self.ports.remove(id);
        let queued: Vec<i64> = self
            .store
            .chat_unsent()
            .unwrap_or_default()
            .into_iter()
            .filter(|l| l.port_id.as_deref() == Some(id))
            .map(|l| l.id)
            .collect();
        for line in queued {
            self.chat_state(line, "failed", Some(why.to_string()));
        }
    }

    fn save_app_ratflectors(&mut self) -> Result<(), ApiError> {
        if let Some(path) = &self.profile_path {
            let entries: Vec<Value> = self
                .app_rfls
                .iter()
                .map(AppRatflector::to_profile)
                .collect();
            let text = std::fs::read_to_string(path)
                .map_err(|e| ApiError::new(E_INTERNAL, format!("{}: {e}", path.display())))?;
            let text = crate::profile::set_ratflectors(&text, &entries).map_err(|e| {
                ApiError::new(E_INVALID, format!("the profile was not changed: {e}"))
            })?;
            return crate::profile::save_text(path, &text)
                .map_err(|e| ApiError::new(E_INTERNAL, e));
        }
        let text = serde_json::to_string(&self.app_rfls)
            .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))?;
        self.store
            .set_setting(KEY, &text, unix_ms())
            .map_err(|e| ApiError::new(E_INTERNAL, e.to_string()))
    }

    fn ports_changed(&mut self) {
        let ports = self.ports_json();
        self.publish("ports.changed", ports);
    }

    pub(super) async fn ratflector_add(&mut self, spec: RatflectorSpec) -> Result<Value, ApiError> {
        let name = spec.name.trim().to_string();
        let host = spec.host.trim().to_string();
        check_name(&name)?;
        check_host(&host)?;
        check_tcp_port(spec.tcp_port)?;
        let password = spec.password.filter(|p| !p.is_empty());
        if let Some(p) = &password {
            check_password(p)?;
        }
        if self.ports.contains_key(&name) || self.app_rfls.iter().any(|r| r.name == name) {
            return Err(invalid(format!(
                "a port named {name} already exists; choose another name"
            )));
        }
        let r = AppRatflector {
            name: name.clone(),
            host,
            tcp_port: spec.tcp_port,
            password,
            disabled: false,
        };
        self.app_rfls.push(r.clone());
        if let Err(e) = self.save_app_ratflectors() {
            self.app_rfls.pop();
            return Err(e);
        }
        self.open_ratflector(&r)
            .map_err(|e| ApiError::new(E_INTERNAL, e))?;
        self.log(
            "info",
            Some(&name),
            &format!("ratflector {name} added: {}", address(&r.host, r.tcp_port)),
        );
        self.ports_changed();
        Ok(json!({ "id": name }))
    }

    pub(super) async fn ratflector_edit(
        &mut self,
        id: &str,
        host: String,
        tcp_port: u16,
        password: Option<Option<String>>,
    ) -> Result<Value, ApiError> {
        let Some(i) = self.app_rfls.iter().position(|r| r.name == id) else {
            return Err(
                if self.ports.get(id).is_some_and(|p| p.kind == "ratflector") {
                    invalid(format!(
                    "{id} is set in the configuration file; change it there and restart the engine"
                ))
                } else {
                    ApiError::new(E_NOT_FOUND, format!("no ratflector {id} added in the app"))
                },
            );
        };
        let host = host.trim().to_string();
        check_host(&host)?;
        check_tcp_port(tcp_port)?;
        let mut r = self.app_rfls[i].clone();
        match password {
            None => {}
            Some(None) => r.password = None,
            Some(Some(p)) if p.is_empty() => r.password = None,
            Some(Some(p)) => {
                check_password(&p)?;
                r.password = Some(p);
            }
        }
        r.host = host;
        r.tcp_port = tcp_port;
        let before = std::mem::replace(&mut self.app_rfls[i], r.clone());
        if let Err(e) = self.save_app_ratflectors() {
            self.app_rfls[i] = before;
            return Err(e);
        }
        // A clash with the configuration file kept it from starting, and
        // a disabled one stays off; both still do.
        let running = self.ports.get(id).is_some_and(|p| p.from_app);
        if running {
            self.close_port(id, "the ratflector's settings changed")
                .await;
            self.open_ratflector(&r)
                .map_err(|e| ApiError::new(E_INTERNAL, e))?;
        }
        self.log(
            "info",
            Some(id),
            &format!(
                "ratflector {id} changed: {}{}",
                address(&r.host, r.tcp_port),
                if r.password.is_some() {
                    ", with a password"
                } else {
                    ""
                }
            ),
        );
        self.ports_changed();
        Ok(json!({ "id": id }))
    }

    pub(super) async fn ratflector_remove(&mut self, id: &str) -> Result<Value, ApiError> {
        let Some(i) = self.app_rfls.iter().position(|r| r.name == id) else {
            return Err(
                if self.ports.get(id).is_some_and(|p| p.kind == "ratflector") {
                    invalid(format!(
                    "{id} is set in the configuration file; remove it there and restart the engine"
                ))
                } else {
                    ApiError::new(E_NOT_FOUND, format!("no ratflector {id} added in the app"))
                },
            );
        };
        let removed = self.app_rfls.remove(i);
        if let Err(e) = self.save_app_ratflectors() {
            self.app_rfls.insert(i, removed);
            return Err(e);
        }
        if self.ports.get(id).is_some_and(|p| p.from_app) {
            self.close_port(id, "the ratflector was removed").await;
        }
        self.log("info", Some(id), &format!("ratflector {id} removed"));
        self.ports_changed();
        Ok(json!({ "id": id }))
    }

    /// Connect a ratflector added in the app, or disconnect it and keep its
    /// settings. Disabling ends its transfers and fails chat lines waiting
    /// on it, as removing does.
    pub(super) async fn ratflector_set_enabled(
        &mut self,
        id: &str,
        enabled: bool,
    ) -> Result<Value, ApiError> {
        let Some(i) = self.app_rfls.iter().position(|r| r.name == id) else {
            return Err(
                if self.ports.get(id).is_some_and(|p| p.kind == "ratflector") {
                    invalid(format!(
                    "{id} is set in the configuration file; to stop it, remove it there and restart the engine"
                ))
                } else {
                    ApiError::new(E_NOT_FOUND, format!("no ratflector {id} added in the app"))
                },
            );
        };
        if self.app_rfls[i].disabled != enabled {
            return Ok(json!({ "id": id, "enabled": enabled }));
        }
        self.app_rfls[i].disabled = !enabled;
        if let Err(e) = self.save_app_ratflectors() {
            self.app_rfls[i].disabled = enabled;
            return Err(e);
        }
        if enabled {
            if self.ports.contains_key(id) {
                self.log(
                    "warn",
                    Some(id),
                    &format!("ratflector {id} is enabled, but a port in the configuration file has its name, so it was not started"),
                );
            } else {
                let r = self.app_rfls[i].clone();
                self.open_ratflector(&r)
                    .map_err(|e| ApiError::new(E_INTERNAL, e))?;
                self.log("info", Some(id), &format!("ratflector {id} enabled"));
            }
        } else {
            if self.ports.get(id).is_some_and(|p| p.from_app) {
                self.close_port(id, "the ratflector was disabled").await;
            }
            self.log("info", Some(id), &format!("ratflector {id} disabled"));
        }
        self.ports_changed();
        Ok(json!({ "id": id, "enabled": enabled }))
    }

    /// The ratflectors added in the app, enabled or not, without passwords.
    /// `running` is false for a disabled one and for one whose name a port
    /// in the configuration file took.
    pub(super) fn app_ratflectors_list(&self) -> Value {
        Value::Array(
            self.app_rfls
                .iter()
                .map(|r| {
                    json!({
                        "id": r.name, "name": r.name, "host": r.host, "tcpPort": r.tcp_port,
                        "address": address(&r.host, r.tcp_port),
                        "login": r.password.is_some(), "enabled": !r.disabled,
                        "running": self.ports.get(&r.name).is_some_and(|p| p.from_app),
                    })
                })
                .collect(),
        )
    }

    /// For support bundles: the ratflectors added in the app, without passwords.
    pub(super) fn app_ratflectors_summary(&self) -> Value {
        Value::Array(
            self.app_rfls
                .iter()
                .map(|r| {
                    json!({
                        "name": r.name, "host": r.host, "tcpPort": r.tcp_port,
                        "password": r.password.as_ref().map(|_| "(set, not included)"),
                        "enabled": !r.disabled,
                    })
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hosts_and_passwords_are_checked() {
        assert!(check_name("sewx").is_ok());
        assert!(check_name("Club net 2").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("a/b").is_err());
        assert!(check_name(&"x".repeat(25)).is_err());
        assert!(check_host("sewx.ratflector.com").is_ok());
        assert!(check_host("192.168.1.20").is_ok());
        assert!(check_host("::1").is_ok());
        assert!(check_host("http://sewx.ratflector.com").is_err());
        assert!(check_host("sewx.ratflector.com/x").is_err());
        assert!(check_host("host name").is_err());
        assert!(check_host("").is_err());
        assert!(check_password("secret").is_ok());
        assert!(check_password("a\r\nUSER x").is_err());
        assert!(check_tcp_port(0).is_err());
        assert_eq!(address("::1", 9000), "[::1]:9000");
        assert_eq!(
            address("sewx.ratflector.com", 9000),
            "sewx.ratflector.com:9000"
        );
    }

    #[test]
    fn stored_lists_without_the_field_are_enabled() {
        let old: Vec<AppRatflector> =
            serde_json::from_str(r#"[{"name":"club","host":"h","tcpPort":9000}]"#).unwrap();
        assert!(!old[0].disabled);
        // An enabled one is stored as before, so an older engine reads it.
        assert!(!serde_json::to_string(&old).unwrap().contains("disabled"));
        let mut off = old[0].clone();
        off.disabled = true;
        assert!(serde_json::to_string(&off)
            .unwrap()
            .contains(r#""disabled":true"#));
    }
}
