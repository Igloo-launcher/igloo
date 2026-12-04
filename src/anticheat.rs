//! AreWeAntiCheatYet (areweanticheatyet.com) tells you whether a game's
//! anti-cheat works on Linux/Proton. One JSON holds every tracked game with a
//! status (`Supported`, `Running`, `Planned`, `Broken`, `Denied`), so one cached
//! download answers "will this game work online?" for the whole library.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::egui::Color32;
use std::time::SystemTime;

/// The raw list from the AreWeAntiCheatYet project.
pub const SOURCE: &str =
    "https://raw.githubusercontent.com/AreWeAntiCheatYet/AreWeAntiCheatYet/master/games.json";

/// Seconds a cached copy stays fresh (7 days, like the ProtonDB cache).
const MAX_AGE: u64 = 7 * 24 * 60 * 60;

/// How well a game runs with its anti-cheat on Linux/Proton.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Supported,
    Running,
    Planned,
    Broken,
    Denied,
}

impl Status {
    /// Parses the capitalised status string the project uses.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "supported" => Some(Status::Supported),
            "running" => Some(Status::Running),
            "planned" => Some(Status::Planned),
            "broken" => Some(Status::Broken),
            "denied" => Some(Status::Denied),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Supported => "Supported",
            Status::Running => "Running",
            Status::Planned => "Planned",
            Status::Broken => "Broken",
            Status::Denied => "Denied",
        }
    }

    /// Green for working, gold for partial, blue for future, red for dead.
    pub fn color(self) -> Color32 {
        match self {
            Status::Supported => Color32::from_rgb(140, 190, 120),
            Status::Running => Color32::from_rgb(214, 178, 92),
            Status::Planned => Color32::from_rgb(120, 160, 220),
            Status::Broken | Status::Denied => Color32::from_rgb(190, 96, 96),
        }
    }
}

/// The parsed database: folded game name -> status.
pub struct Db {
    games: HashMap<String, Status>,
}

/// Folds a title the way the rest of the app does (lowercase alphanumerics).
fn fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Parses the raw games JSON into a lookup table.
pub fn parse(text: &str) -> Result<Db, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "AreWeAntiCheatYet sent something unreadable.".to_string())?;
    let list = value
        .as_array()
        .ok_or_else(|| "AreWeAntiCheatYet sent something unreadable.".to_string())?;
    let mut games = HashMap::new();
    for item in list {
        let (Some(name), Some(status)) =
            (item.get("name").and_then(|v| v.as_str()), item.get("status").and_then(|v| v.as_str()))
        else {
            continue;
        };
        if let Some(st) = Status::parse(status) {
            games.insert(fold(name), st);
        }
    }
    Ok(Db { games })
}

impl Db {
    /// The anti-cheat status for a game title, when it is tracked at all.
    pub fn lookup(&self, title: &str) -> Option<Status> {
        self.games.get(&fold(title)).copied()
    }
}

/// Where the cached copy lives.
pub fn cache_path() -> PathBuf {
    crate::paths::data_root().join("anticheat").join("games.json")
}

/// A cached database that is still fresh.
pub fn cached() -> Option<Db> {
    let path = cache_path();
    let meta = std::fs::metadata(&path).ok()?;
    let age = SystemTime::now()
        .duration_since(meta.modified().ok()?)
        .ok()?;
    if age.as_secs() > MAX_AGE {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    parse(&text).ok()
}

/// Downloads and caches the current list (up to 10 s, no dependencies).
pub fn fetch_and_cache() -> Result<Db, String> {
    let out = std::process::Command::new("curl")
        .args(["-sSfL", "--max-time", "10", SOURCE])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("Could not run curl: {e}"))?;
    if !out.status.success() {
        return Err("AreWeAntiCheatYet did not answer.".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let db = parse(&text)?;
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = crate::paths::write_atomic(&path, text.as_bytes());
    Ok(db)
}

/// Cached first, network second.
pub fn database() -> Result<Db, String> {
    if let Some(hit) = cached() {
        return Ok(hit);
    }
    fetch_and_cache()
}

/// Test hook: keeps `database` reachable for the ignored network test.
#[allow(dead_code)]
fn _database_is_used_by_tests() {
    let _ = database();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_parse_and_colour() {
        assert_eq!(Status::parse("Supported"), Some(Status::Supported));
        assert_eq!(Status::parse("broken"), Some(Status::Broken));
        assert_eq!(Status::parse("Denied "), Some(Status::Denied));
        assert_eq!(Status::parse("nope"), None);
        // green for working, red for dead
        assert_ne!(Status::Supported.color(), Status::Broken.color());
    }

    #[test]
    fn parses_the_real_shape_and_looks_up_by_folded_name() {
        let db = parse(
            r#"[
            {"name":"Rocket League®","status":"Supported","anticheats":["Easy Anti-Cheat"]},
            {"name":"Rust","status":"Running","anticheats":["EAC","BattlEye"]},
            {"name":" Destiny 2 ","status":"Denied","anticheats":["BattlEye"]}
        ]"#,
        )
        .expect("parses");
        assert_eq!(db.lookup("Rocket League"), Some(Status::Supported));
        assert_eq!(db.lookup("rocketleague"), Some(Status::Supported));
        assert_eq!(db.lookup("Rust"), Some(Status::Running));
        assert_eq!(db.lookup("destiny 2"), Some(Status::Denied));
        assert_eq!(db.lookup("Unknown Game"), None);
    }

    #[test]
    fn garbage_fails_cleanly() {
        assert!(parse("<html>nope</html>").is_err());
        assert!(parse("[]").is_ok(), "an empty list is a valid empty database");
    }

    /// The real database parses and answers for known games (network; skip offline).
    #[test]
    #[ignore]
    fn real_database_looks_up_rocket_league() {
        let db = database().expect("fetch or cache");
        assert_eq!(db.lookup("Rocket League"), Some(Status::Supported));
    }
}
