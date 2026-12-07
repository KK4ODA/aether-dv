//! Saved repeaters per radio port (docs/10 §4.12). The operator picks one
//! in the app; the engine changes only the port's route, and the operator
//! tunes the radio. The configuration file's `[port.route]` stays the
//! starting point: the app's choice is kept across restarts until the
//! file's route itself changes.
//!
//! Stored as JSON in the `settings` table under [`key`].

use serde::{Deserialize, Serialize};

use crate::route::{parse_repeater, Route, Scope};

/// Most saved repeaters per port.
pub const MAX_FAVORITES: usize = 24;

/// Settings key for a port's saved repeaters.
pub fn key(port: &str) -> String {
    format!("route.favorites.{port}")
}

/// One saved repeater: call sign and module ("W4DOC B") and the scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub repeater: String,
    /// "repeater" (this repeater only) or "reflector" (the linked reflector).
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Favorite {
    /// Check and normalise: repeater as "CALL M", scope as stored.
    pub fn new(repeater: &str, scope: &str, name: Option<&str>) -> Result<Favorite, String> {
        let r1 = parse_repeater(repeater)?;
        let scope = match scope {
            "repeater" | "reflector" => scope.to_string(),
            other => {
                return Err(format!(
                    "scope '{other}': use \"repeater\" (this repeater only) or \"reflector\" (the linked reflector)"
                ))
            }
        };
        let name = name
            .map(|n| n.trim().chars().take(32).collect::<String>())
            .filter(|n| !n.is_empty());
        Ok(Favorite {
            repeater: display(&r1),
            scope,
            name,
        })
    }

    /// "W4DOC B (this repeater only)".
    pub fn label(&self) -> String {
        let scope = if self.scope == "reflector" {
            "linked reflector"
        } else {
            "this repeater only"
        };
        format!("{} ({scope})", self.repeater)
    }

    /// Same repeater and scope (the name doesn't count).
    pub fn same(&self, other: &Favorite) -> bool {
        self.r1() == other.r1() && self.scope == other.scope
    }

    fn r1(&self) -> Option<String> {
        parse_repeater(&self.repeater).ok()
    }

    pub fn route(&self) -> Route {
        Route {
            scope: if self.scope == "reflector" {
                Scope::Reflector
            } else {
                Scope::Repeater
            },
            repeater: self.r1(),
        }
    }
}

/// "W4DOC  B" (R1 form) to "W4DOC B".
fn display(r1: &str) -> String {
    format!("{} {}", r1[..7].trim_end(), &r1[7..])
}

/// A port's saved repeaters and the operator's choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortRoutes {
    pub favorites: Vec<Favorite>,
    /// In use instead of the configuration file's route (`None` = the
    /// file's route).
    #[serde(default)]
    pub active: Option<Favorite>,
    /// The configuration file's route when `active` was chosen.
    #[serde(default)]
    pub config: Option<Favorite>,
}

/// The result of reading a port's saved state at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub routes: PortRoutes,
    /// The route to use now.
    pub current: Favorite,
    /// Something to tell the operator (the file's route replaced a choice).
    pub note: Option<String>,
}

impl PortRoutes {
    /// The route in use: the operator's choice or the file's.
    pub fn current<'a>(&'a self, config: &'a Favorite) -> &'a Favorite {
        self.active.as_ref().unwrap_or(config)
    }

    /// Add a repeater, or rename one already saved.
    pub fn add(&mut self, f: Favorite) -> Result<(), String> {
        if let Some(old) = self.favorites.iter_mut().find(|o| o.same(&f)) {
            if f.name.is_some() {
                old.name = f.name;
            }
            return Ok(());
        }
        if self.favorites.len() >= MAX_FAVORITES {
            return Err(format!(
                "at most {MAX_FAVORITES} saved repeaters per port; remove one first"
            ));
        }
        self.favorites.push(f);
        Ok(())
    }

    /// Remove a saved repeater. The one in use can't be removed.
    pub fn remove(&mut self, f: &Favorite, config: &Favorite) -> Result<(), String> {
        if self.current(config).same(f) {
            return Err(format!(
                "{} is the repeater in use; use another one first",
                f.repeater
            ));
        }
        let before = self.favorites.len();
        self.favorites.retain(|o| !o.same(f));
        if self.favorites.len() == before {
            return Err(format!("{} ({}) is not saved", f.repeater, f.scope));
        }
        Ok(())
    }

    /// Use a repeater (saving it if new). Returns false if it was already
    /// in use.
    pub fn use_(&mut self, f: Favorite, config: &Favorite) -> Result<bool, String> {
        if self.current(config).same(&f) {
            return Ok(false);
        }
        self.add(f.clone())?;
        let saved = self
            .favorites
            .iter()
            .find(|o| o.same(&f))
            .cloned()
            .unwrap_or(f);
        if saved.same(config) {
            self.active = None;
            self.config = None;
        } else {
            self.active = Some(saved);
            self.config = Some(config.clone());
        }
        Ok(true)
    }
}

/// At start: the stored state (JSON, if any) against the configuration
/// file's route for this port.
pub fn resolve(stored: Option<&str>, config: &Favorite) -> Resolved {
    let mut routes: PortRoutes = stored
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    routes.favorites.retain(|f| f.r1().is_some());
    let mut note = None;
    if let Some(active) = routes.active.clone() {
        let file_changed = !routes.config.as_ref().is_some_and(|c| c.same(config));
        if file_changed || active.r1().is_none() {
            note = Some(format!(
                "the configuration file's route changed to {}, so it replaces {} chosen in the app",
                config.label(),
                active.label()
            ));
            routes.active = None;
            routes.config = None;
        }
    }
    if !routes.favorites.iter().any(|f| f.same(config)) {
        routes.favorites.insert(0, config.clone());
        routes.favorites.truncate(MAX_FAVORITES);
    }
    let current = routes.current(config).clone();
    Resolved {
        routes,
        current,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fav(r: &str, s: &str) -> Favorite {
        Favorite::new(r, s, None).unwrap()
    }

    #[test]
    fn normalises_and_checks() {
        let f = Favorite::new(" w4doc   b ", "repeater", Some("  Atlanta  ")).unwrap();
        assert_eq!(f.repeater, "W4DOC B");
        assert_eq!(f.name.as_deref(), Some("Atlanta"));
        assert_eq!(f.route().repeater.as_deref(), Some("W4DOC  B"));
        assert!(Favorite::new("W4DOC", "repeater", None).is_err());
        assert!(Favorite::new("W4DOC B", "direct", None).is_err());
        assert!(fav("W4DOC B", "repeater").same(&fav("W4DOC  B", "repeater")));
        assert!(!fav("W4DOC B", "repeater").same(&fav("W4DOC B", "reflector")));
    }

    #[test]
    fn first_start_seeds_the_file_route() {
        let cfg = fav("WX4GPB C", "repeater");
        let r = resolve(None, &cfg);
        assert_eq!(r.routes.favorites, vec![cfg.clone()]);
        assert_eq!(r.current, cfg);
        assert_eq!(r.note, None);
    }

    #[test]
    fn a_choice_is_kept_while_the_file_route_is_unchanged() {
        let cfg = fav("WX4GPB C", "repeater");
        let mut routes = resolve(None, &cfg).routes;
        assert!(routes.use_(fav("W4DOC B", "repeater"), &cfg).unwrap());
        let json = serde_json::to_string(&routes).unwrap();
        let r = resolve(Some(&json), &cfg);
        assert_eq!(r.current, fav("W4DOC B", "repeater"));
        assert_eq!(r.note, None);
        assert_eq!(r.routes.favorites.len(), 2);
    }

    #[test]
    fn a_choice_is_dropped_when_the_file_route_changed() {
        let cfg = fav("WX4GPB C", "repeater");
        let mut routes = resolve(None, &cfg).routes;
        routes.use_(fav("W4DOC B", "repeater"), &cfg).unwrap();
        let json = serde_json::to_string(&routes).unwrap();
        let new_cfg = fav("KK4XYZ B", "repeater");
        let r = resolve(Some(&json), &new_cfg);
        assert_eq!(r.current, new_cfg);
        assert!(r
            .note
            .unwrap()
            .contains("configuration file's route changed"));
        assert_eq!(r.routes.active, None);
        // The saved list keeps both, plus the new file route first.
        assert_eq!(r.routes.favorites.len(), 3);
        assert!(r.routes.favorites[0].same(&new_cfg));
    }

    #[test]
    fn going_back_to_the_file_route_clears_the_choice() {
        let cfg = fav("WX4GPB C", "repeater");
        let mut routes = resolve(None, &cfg).routes;
        routes.use_(fav("W4DOC B", "reflector"), &cfg).unwrap();
        assert!(routes.active.is_some());
        assert!(routes.use_(cfg.clone(), &cfg).unwrap());
        assert_eq!(routes.active, None);
        assert!(!routes.use_(cfg.clone(), &cfg).unwrap(), "already in use");
    }

    #[test]
    fn the_route_in_use_cant_be_removed() {
        let cfg = fav("WX4GPB C", "repeater");
        let mut routes = resolve(None, &cfg).routes;
        routes.add(fav("W4DOC B", "repeater")).unwrap();
        assert!(routes.remove(&cfg, &cfg).is_err());
        routes.use_(fav("W4DOC B", "repeater"), &cfg).unwrap();
        assert!(routes.remove(&fav("W4DOC B", "repeater"), &cfg).is_err());
        routes.remove(&cfg, &cfg).unwrap();
        assert_eq!(routes.favorites.len(), 1);
        assert!(routes.remove(&cfg, &cfg).is_err(), "not saved any more");
    }

    #[test]
    fn adding_again_renames() {
        let cfg = fav("WX4GPB C", "repeater");
        let mut routes = resolve(None, &cfg).routes;
        routes
            .add(Favorite::new("wx4gpb c", "repeater", Some("Home")).unwrap())
            .unwrap();
        assert_eq!(routes.favorites.len(), 1);
        assert_eq!(routes.favorites[0].name.as_deref(), Some("Home"));
    }

    #[test]
    fn bad_stored_json_starts_over() {
        let cfg = fav("WX4GPB C", "repeater");
        let r = resolve(Some("{\"favorites\": 3}"), &cfg);
        assert_eq!(r.routes.favorites, vec![cfg]);
    }
}
