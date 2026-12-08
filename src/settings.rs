//! Persistent settings and game library (JSON in XDG_DATA_HOME/igloo/).

use crate::optiscaler::ProxyDll;
use crate::runner::Method;
use crate::system::SystemInfo;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LsfgOpts {
    pub on: bool,
    pub multiplier: u32,
    pub flow_scale: f32,
    pub performance: bool,
    pub hdr: bool,
}

impl Default for LsfgOpts {
    fn default() -> Self {
        Self {
            on: false,
            multiplier: 2,
            flow_scale: 0.75,
            performance: true,
            hdr: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerfOpts {
    pub ntsync: bool,
    pub esync_fsync: bool,
    pub gamemode: bool,
    pub mangohud: bool,
    pub shader_cache: bool,
    pub nvapi: bool,
    pub radv_gpl: bool,
    pub low_vram_guard: bool,
    pub smart_fps_cap: bool,
    /// 0 = use smart_fps_cap; >0 = explicit FPS limit.
    pub fps_cap: u32,
    pub optiscaler: bool,
    pub optiscaler_proxy: ProxyDll,
    pub lsfg: LsfgOpts,
    pub hardware_tuned: bool,
}

impl Default for PerfOpts {
    fn default() -> Self {
        Self {
            ntsync: true,
            esync_fsync: true,
            gamemode: true,
            mangohud: false,
            shader_cache: true,
            nvapi: false,
            radv_gpl: false,
            low_vram_guard: false,
            smart_fps_cap: true,
            fps_cap: 0,
            optiscaler: false,
            optiscaler_proxy: ProxyDll::Dxgi,
            lsfg: LsfgOpts::default(),
            hardware_tuned: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub exe: PathBuf,
    pub working_dir: Option<PathBuf>,
    pub native: bool,
    pub runner: Option<String>,
    pub prefix: Option<PathBuf>,
    /// Quick per-game internet kill switch (`bwrap --unshare-net` / `firejail` / `unshare`).
    pub offline: bool,
    pub pinned: bool,
    pub args: String,
    pub env_lines: String,
    pub perf: PerfOpts,
    pub last_played: Option<u64>,
    pub total_secs: u64,
    pub notes: String,
    pub source: String,
    pub source_key: String,
    pub steam_appid: Option<u64>,
}

impl Default for Game {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            exe: PathBuf::new(),
            working_dir: None,
            native: false,
            runner: None,
            prefix: None,
            offline: false,
            pinned: false,
            args: String::new(),
            env_lines: String::new(),
            perf: PerfOpts::default(),
            last_played: None,
            total_secs: 0,
            notes: String::new(),
            source: String::new(),
            source_key: String::new(),
            steam_appid: None,
        }
    }
}

impl Game {
    pub fn effective_working_dir(&self) -> PathBuf {
        self.working_dir
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| self.exe.parent().map(PathBuf::from))
            .unwrap_or_else(crate::paths::home)
    }

    pub fn effective_prefix(&self, settings: &Settings) -> PathBuf {
        self.prefix
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| settings.prefixes_root().join(&self.id))
    }
}

/// Where the frame-rate counter sits on screen. The values are MangoHud's own names, so
/// they can be handed to it unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FpsCorner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl FpsCorner {
    pub const ALL: [FpsCorner; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }

    pub fn mangohud(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub runner: String,
    pub method: Method,
    pub prefixes_dir: String,
    pub optiscaler_path: String,
    pub lsfg_dll: String,
    /// 0 = auto-detect from xrandr (falls back to 60 Hz).
    pub refresh_hz: u32,
    pub vrr: bool,
    #[serde(default = "yes")]
    pub auto_tune_on_add: bool,
    #[serde(default = "yes")]
    pub auto_import_stores: bool,
    /// On by default: cover art comes from the store's own CDN (Steam, or the artwork Heroic
    /// already downloaded), so no API key is needed. Turn it off to stay fully offline.
    #[serde(default = "yes")]
    pub fetch_art: bool,
    /// Opt-in: a small square icon per game in the library list, cut from the same store art.
    /// Off by default so a plain install never touches the network for decoration.
    #[serde(default)]
    pub fetch_icons: bool,
    /// Hides account names and anything that points at your home folder, for
    /// screenshots and streams. Off by default.
    #[serde(default)]
    pub streamer_mode: bool,
    /// Sub-option of streamer mode: also hides CPU, GPU, RAM and refresh rate.
    #[serde(default)]
    pub hide_specs: bool,
    /// SteamGridDB API key (free, from steamgriddb.com/profile/preferences/api).
    #[serde(default)]
    pub steamgriddb_key: String,
    /// Explicit path to the `legendary` binary, when it is not on `PATH`.
    #[serde(default)]
    pub epic_path: String,
    /// Where Epic downloads are put (empty = `~/Games/Epic`).
    #[serde(default)]
    pub epic_install_dir: String,
    /// Off by default: a detected update waits in the Downloads queue until the user
    /// presses Start. Turn this on to have the queue begin on its own.
    #[serde(default)]
    pub auto_start_downloads: bool,
    /// Corner for the in-game FPS counter.
    #[serde(default)]
    pub fps_position: FpsCorner,
    pub selected_game: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            runner: String::new(),
            method: Method::Auto,
            prefixes_dir: String::new(),
            optiscaler_path: String::new(),
            lsfg_dll: String::new(),
            refresh_hz: 0,
            vrr: true,
            auto_tune_on_add: true,
            auto_import_stores: true,
            fetch_art: true,
            streamer_mode: false,
            hide_specs: false,
            fetch_icons: false,
            steamgriddb_key: String::new(),
            epic_path: String::new(),
            epic_install_dir: String::new(),
            auto_start_downloads: false,
            fps_position: FpsCorner::TopLeft,
            selected_game: None,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        Self::load_checked().0
    }

    /// Like `load`, plus a message when the file existed but could not be read.
    pub fn load_checked() -> (Self, Option<String>) {
        load_json(&crate::paths::settings_file())
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = crate::paths::write_atomic(&crate::paths::settings_file(), json.as_bytes());
        }
    }

    pub fn prefixes_root(&self) -> PathBuf {
        let t = self.prefixes_dir.trim();
        if t.is_empty() {
            crate::paths::prefixes_dir()
        } else {
            PathBuf::from(t)
        }
    }

    pub fn effective_hz(&self, sys: &SystemInfo) -> u32 {
        if self.refresh_hz > 0 {
            self.refresh_hz
        } else {
            sys.refresh_hz.unwrap_or(60)
        }
    }
}

/// One finished download, kept so the Downloads page can show a history.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Download {
    pub title: String,
    pub store: String,
    /// "Install" or "Update".
    pub kind: String,
    /// Bytes installed, when the store reports a size.
    pub size: u64,
    pub finished: u64,
    /// When it was put in the queue. Only meaningful for pending entries.
    pub added: u64,
    /// Epic app name, so the entry can be updated or played again.
    pub app_name: String,
    pub version: String,
    /// "Windows" or "Linux", for the platform label beside the size.
    pub platform: String,
    pub exe: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub games: Vec<Game>,
    pub ignored_sources: Vec<String>,
    /// Newest first. Capped so the file cannot grow without bound.
    pub downloads: Vec<Download>,
    /// Updates waiting to be downloaded. Nothing here runs on its own unless
    /// `Settings::auto_start_downloads` is on, or the user presses Start.
    pub queue: Vec<Download>,
}

impl Library {
    pub fn load() -> Self {
        Self::load_checked().0
    }

    /// Like `load`, plus a message when the file existed but could not be read.
    pub fn load_checked() -> (Self, Option<String>) {
        let (mut lib, problem): (Library, _) = load_json(&crate::paths::library_file());
        lib.dedup_exes();
        lib.drop_steam_tools();
        (lib, problem)
    }

    /// Two entries pointing at the same program are one game: a store import and an
    /// "Add to library" click could both add it. The first entry wins; this runs on
    /// every load so an old duplicate disappears without a migration script.
    pub fn dedup_exes(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        self.games.retain(|g| {
            let key = g.exe.to_string_lossy().to_lowercase();
            if key.is_empty() {
                return true;
            }
            if seen.contains(&key) {
                return false;
            }
            seen.push(key);
            true
        });
    }

    /// Steam's runtimes and Proton builds ship as normal app manifests, so an older
    /// import can still have one sitting in the library. Anything the importer's tool
    /// filter rejects is dropped here too, on every load.
    pub fn drop_steam_tools(&mut self) {
        self.games
            .retain(|g| !crate::importer::is_steam_runtime_or_tool(g.steam_appid, &g.name));
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = crate::paths::write_atomic(&crate::paths::library_file(), json.as_bytes());
        }
    }

    pub fn get(&self, id: &str) -> Option<&Game> {
        self.games.iter().find(|g| g.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Game> {
        self.games.iter_mut().find(|g| g.id == id)
    }

    pub fn unique_id(&self, name: &str) -> String {
        let base = crate::paths::slug(name);
        if !self.games.iter().any(|g| g.id == base) {
            return base;
        }
        for i in 2..1000 {
            let candidate = format!("{base}-{i}");
            if !self.games.iter().any(|g| g.id == candidate) {
                return candidate;
            }
        }
        format!("{base}-{}", crate::paths::now_secs())
    }
}

/// Reads a JSON file. A missing file is a normal first run. A file that exists but
/// does not parse is renamed to `<name>.broken-<unix time>` before the defaults are
/// returned, so the next save cannot overwrite the user's data, and the returned
/// message says where it went.
fn load_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> (T, Option<String>) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (T::default(), None),
        Err(e) => {
            let msg = format!("Could not read {}: {e}", path.display());
            eprintln!("{msg}");
            return (T::default(), Some(msg));
        }
    };
    match serde_json::from_str(&text) {
        Ok(v) => (v, None),
        Err(e) => {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let backup = path.with_file_name(format!("{name}.broken-{secs}"));
            let msg = match std::fs::rename(path, &backup) {
                Ok(()) => format!(
                    "{name} could not be read ({e}). It was kept beside it as {name}.broken-{secs} and Igloo started with defaults."
                ),
                Err(re) => format!("{name} could not be read ({e}) and could not be set aside ({re})."),
            };
            eprintln!("{msg}");
            (T::default(), Some(msg))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_json_is_set_aside_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("igloo-broken-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("games.json");
        std::fs::write(&path, "{\"games\": [ oops").unwrap();
        let (lib, problem): (Library, _) = load_json(&path);
        assert!(lib.games.is_empty());
        assert!(problem.is_some());
        assert!(!path.exists(), "the broken file must be moved out of the way");
        let kept: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "{\"games\": [ oops");
        // A missing file is a normal first run, not a problem.
        let (_, none): (Library, _) = load_json(&dir.join("absent.json"));
        assert!(none.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_id_avoids_collisions() {
        let mut lib = Library::default();
        let id1 = lib.unique_id("Hades II");
        lib.games.push(Game {
            id: id1.clone(),
            name: "Hades II".into(),
            ..Game::default()
        });
        let id2 = lib.unique_id("Hades II");
        assert_ne!(id1, id2);
    }

    #[test]
    fn duplicate_exes_collapse_to_one_game() {        let mut lib = Library::default();
        lib.games.push(Game {
            id: "g0".into(),
            name: "Rocket League".into(),
            exe: "/mnt/games/epic_games_wine/Rocket_league/rocketleague/Binaries/Win64/Launcher.exe"
                .into(),
            source_key: "heroic:Sugar".into(),
            ..Game::default()
        });
        // Case differs, still the same file on a case-insensitive mount.
        lib.games.push(Game {
            id: "g1".into(),
            name: "Rocket League".into(),
            exe: "/MNT/GAMES/epic_games_wine/Rocket_league/rocketleague/Binaries/Win64/Launcher.exe"
                .into(),
            source_key: "epic:Sugar".into(),
            ..Game::default()
        });
        lib.games.push(Game {
            id: "g2".into(),
            name: "No exe yet".into(),
            source_key: "manual:x".into(),
            ..Game::default()
        });
        lib.dedup_exes();
        assert_eq!(lib.games.len(), 2, "the twin collapses, the no-exe game stays");
        assert_eq!(lib.games[0].source_key, "heroic:Sugar", "first entry wins");
    }

    #[test]
    fn steam_runtimes_never_stay_in_the_library() {
        let mut lib = Library::default();
        lib.games.push(Game {
            id: "tool".into(),
            name: "Legacy Steam Runtime".into(),
            exe: "/mnt/games/steam_linux/Games/steamapps/common/LegacySteamRuntime/x".into(),
            source: "Steam".into(),
            steam_appid: Some(4690330),
            ..Game::default()
        });
        lib.games.push(Game {
            id: "runtime-by-name".into(),
            name: "Steam Linux Runtime - Sniper".into(),
            source: "Steam".into(),
            ..Game::default()
        });
        lib.games.push(Game {
            id: "real".into(),
            name: "Garry's Mod".into(),
            exe: "/mnt/games/steam_linux/Games/steamapps/common/GarrysMod/hl2.sh".into(),
            source: "Steam".into(),
            steam_appid: Some(4000),
            ..Game::default()
        });
        lib.drop_steam_tools();
        assert_eq!(lib.games.len(), 1, "tools drop, games stay");
        assert_eq!(lib.games[0].id, "real");
    }

    #[test]
    fn queued_downloads_round_trip_and_stay_opt_in() {
        // Older games.json files have no queue, and auto-start must stay off unless set.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.auto_start_downloads);
        let old_lib: Library = serde_json::from_str("{}").unwrap();
        assert!(old_lib.queue.is_empty());

        let lib = Library {
            queue: vec![Download {
                title: "Brotato".into(),
                store: "Epic Games".into(),
                kind: "Update".into(),
                added: 1_700_000_000,
                app_name: "Boga".into(),
                version: "v1.2.0.5".into(),
                platform: "Windows".into(),
                ..Download::default()
            }],
            ..Library::default()
        };
        let json = serde_json::to_string(&lib).unwrap();
        let back: Library = serde_json::from_str(&json).unwrap();
        assert_eq!(back.queue.len(), 1);
        assert_eq!(back.queue[0].kind, "Update");
        assert_eq!(back.queue[0].added, 1_700_000_000);
    }
}
