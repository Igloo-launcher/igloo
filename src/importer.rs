//! Automatic read-only game discovery from Steam and Heroic (native & Flatpak).
//!
//! Reads Steam `libraryfolders.vdf` + `appmanifest_*.acf` and Heroic's `installed.json` /
//! `sideload_apps/library.json` + `GamesConfig/<id>.json` without modifying either app's files.

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ImportedGame {
    pub name: String,
    pub exe: PathBuf,
    pub native: bool,
    pub prefix: Option<PathBuf>,
    pub args: String,
    pub source: String,
    pub source_key: String,
    pub steam_appid: Option<u64>,
}

/// A game launcher we can import an existing library from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Steam,
    Heroic,
    Lutris,
    Faugus,
}

impl Source {
    /// Only the launchers actually installed on this machine, in menu order.
    pub fn installed() -> Vec<Source> {
        [Source::Steam, Source::Heroic, Source::Lutris, Source::Faugus]
            .into_iter()
            .filter(|s| s.is_present())
            .collect()
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Steam => "Steam",
            Source::Heroic => "Heroic",
            Source::Lutris => "Lutris",
            Source::Faugus => "Faugus",
        }
    }

    /// Whether this launcher's config exists on disk (so we only offer real options).
    pub fn is_present(self) -> bool {
        match self {
            Source::Steam => !steam_roots().is_empty(),
            Source::Heroic => !heroic_roots().is_empty(),
            Source::Lutris => lutris_db_file().is_some(),
            Source::Faugus => faugus_games_file().is_some(),
        }
    }

    pub fn discover(self) -> Vec<ImportedGame> {
        match self {
            Source::Steam => discover_steam(),
            Source::Heroic => discover_heroic(),
            Source::Lutris => discover_lutris(),
            Source::Faugus => discover_faugus(),
        }
    }
}

pub fn discover_all() -> Vec<ImportedGame> {
    let mut out = discover_steam();
    out.extend(discover_heroic());
    out.extend(discover_lutris());
    out.extend(discover_faugus());
    out
}

// ---------- Steam ----------

pub fn steam_roots() -> Vec<PathBuf> {
    let home = crate::paths::home();
    let mut roots = vec![
        home.join(".steam/root"),
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
        home.join("snap/steam/common/.local/share/Steam"),
    ];
    roots.retain(|r| r.is_dir());
    let mut seen = Vec::new();
    roots.retain(|r| {
        let c = r.canonicalize().unwrap_or_else(|_| r.clone());
        let new = !seen.contains(&c);
        seen.push(c);
        new
    });
    roots
}

fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for line in text.lines() {
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 4 && parts[1] == "path" {
                let p = PathBuf::from(parts[3].replace("\\\\", "\\"));
                if p.is_dir() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn parse_acf_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let parts: Vec<&str> = line.split('"').collect();
        if parts.len() >= 4 && parts[1].eq_ignore_ascii_case(key) {
            return Some(parts[3].replace("\\\\", "\\"));
        }
    }
    None
}

/// Steam ships runtimes, Proton builds and redistributables as normal app manifests,
/// so they turn up in the library scan. This says "not a game", by appid or by name.
pub fn is_steam_runtime_or_tool(appid: Option<u64>, name: &str) -> bool {
    const KNOWN_TOOLS: &[u64] = &[
        228980,  // Steamworks Common Redistributables
        1070560, // Steam Linux Runtime - Soldier
        1391110, // Steam Linux Runtime - Sniper
        1628350, // Steam Linux Runtime 3.0 (sniper)
        1493710, // Proton Experimental
        1826330, // Proton EasyAntiCheat Runtime
        1161040, // Proton BattlEye Runtime
        2348590, // Proton 8
        2805730, // Proton 9
        3658110, // Proton 10
        4183110, // Proton
        4690330, // Legacy Steam Runtime
    ];
    if let Some(id) = appid {
        if KNOWN_TOOLS.contains(&id) {
            return true;
        }
    }
    let l = name.to_ascii_lowercase();
    l.starts_with("proton ")
        || l.starts_with("proton-")
        || l.contains("steam runtime")
        || l.contains("steam linux runtime")
        || l.contains("steamworks common")
        || l.contains("dedicated server")
        || l.ends_with(" sdk")
}

pub fn discover_steam() -> Vec<ImportedGame> {
    let mut games = Vec::new();
    let mut seen_appids = Vec::new();

    for root in steam_roots() {
        for lib in steam_libraries(&root) {
            let steamapps = lib.join("steamapps");
            let Ok(rd) = std::fs::read_dir(&steamapps) else {
                continue;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                let fname = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Some(appid) = parse_acf_field(&text, "appid").and_then(|s| s.parse::<u64>().ok()) else {
                    continue;
                };
                if seen_appids.contains(&appid) {
                    continue;
                }
                let Some(name) = parse_acf_field(&text, "name") else {
                    continue;
                };
                if is_steam_runtime_or_tool(Some(appid), &name) {
                    continue;
                }
                let Some(installdir) = parse_acf_field(&text, "installdir") else {
                    continue;
                };
                let game_dir = steamapps.join("common").join(&installdir);
                if !game_dir.is_dir() {
                    continue;
                }

                let compat_pfx = steamapps.join("compatdata").join(appid.to_string()).join("pfx");
                let has_proton_prefix = compat_pfx.is_dir();

                let Some((exe, native)) = pick_game_exe(&game_dir, &name, has_proton_prefix) else {
                    continue;
                };
                seen_appids.push(appid);
                games.push(ImportedGame {
                    name,
                    exe,
                    native,
                    prefix: (!native && has_proton_prefix).then_some(compat_pfx),
                    args: String::new(),
                    source: "Steam".into(),
                    source_key: format!("steam:{appid}"),
                    steam_appid: Some(appid),
                });
            }
        }
    }
    games
}

fn is_noise_exe(name_lower: &str) -> bool {
    const NOISE: &[&str] = &[
        "unins",
        "uninstall",
        "crashhandler",
        "crashreport",
        "unitycrashhandler",
        "ue4prereq",
        "ueprereq",
        "vc_redist",
        "vcredist",
        "dxsetup",
        "dotnet",
        "easyanticheat",
        "battleye",
        "beservice",
        "setup",
        "updater",
        "cefprocess",
        "webhelper",
        "redist",
        "7za",
    ];
    NOISE.iter().any(|n| name_lower.contains(n))
}

fn score_exe(path: &Path, game_name_lower: &str) -> i32 {
    let fname = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if is_noise_exe(&fname) {
        return -1000;
    }
    let mut score = 0;
    let clean_game: String = game_name_lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let clean_exe: String = fname
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if !clean_game.is_empty() && clean_exe == clean_game {
        score += 100;
    } else if !clean_game.is_empty() && (clean_exe.contains(&clean_game) || clean_game.contains(&clean_exe)) {
        score += 50;
    }
    if fname.contains("shipping") || fname.contains("win64") || fname.contains("launcher") {
        score += 20;
    }
    // Prefer larger executables when names are generic
    if let Ok(m) = path.metadata() {
        score += ((m.len() / (1024 * 1024)).min(30)) as i32;
    }
    score
}

fn pick_game_exe(dir: &Path, game_name: &str, prefer_windows: bool) -> Option<(PathBuf, bool)> {
    let mut win_cands = Vec::new();
    let mut linux_cands = Vec::new();
    collect_cands(dir, 0, 3, &mut win_cands, &mut linux_cands);

    let lower = game_name.to_ascii_lowercase();
    win_cands.sort_by_key(|p| -score_exe(p, &lower));
    linux_cands.sort_by_key(|p| -score_exe(p, &lower));

    let best_win = win_cands.into_iter().find(|p| score_exe(p, &lower) > -500);
    let best_linux = linux_cands.into_iter().find(|p| score_exe(p, &lower) > -500);

    if prefer_windows {
        best_win
            .map(|p| (p, false))
            .or_else(|| best_linux.map(|p| (p, true)))
    } else {
        best_linux
            .map(|p| (p, true))
            .or_else(|| best_win.map(|p| (p, false)))
    }
}

fn collect_cands(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    win: &mut Vec<PathBuf>,
    linux: &mut Vec<PathBuf>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if depth < max_depth {
                let dname = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if matches!(
                    dname.as_str(),
                    "engine" | "content" | "assets" | "data" | "localization" | "mono" | "locales"
                ) {
                    continue;
                }
                collect_cands(&p, depth + 1, max_depth, win, linux);
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "exe" {
            win.push(p);
        } else if depth == 0 && (ext == "sh" || ext == "x86_64" || ext.is_empty()) {
            if is_elf_or_script(&p) {
                linux.push(p);
            }
        }
    }
}

fn is_elf_or_script(p: &Path) -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    let Ok(m) = p.metadata() else {
        return false;
    };
    if m.permissions().mode() & 0o111 == 0 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let mut head = [0u8; 4];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    head == *b"\x7fELF" || head.starts_with(b"#!")
}

// ---------- Heroic ----------

pub fn heroic_roots() -> Vec<PathBuf> {
    let home = crate::paths::home();
    let mut roots = vec![
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        home.join(".config/heroic"),
    ];
    roots.retain(|r| r.is_dir());
    roots
}

pub fn discover_heroic() -> Vec<ImportedGame> {
    let mut games = Vec::new();
    let mut seen = Vec::new();

    for root in heroic_roots() {
        // 1. Epic (legendary)
        collect_heroic_map(
            &root,
            &root.join("legendaryConfig/legendary/installed.json"),
            "Heroic (Epic)",
            &mut seen,
            &mut games,
        );
        // 2. GOG
        collect_heroic_installed_list(
            &root,
            &root.join("gog_store/installed.json"),
            "Heroic (GOG)",
            &mut seen,
            &mut games,
        );
        // 3. Amazon (nile)
        collect_heroic_installed_list(
            &root,
            &root.join("nile_store/installed.json"),
            "Heroic (Amazon)",
            &mut seen,
            &mut games,
        );
        // 4. Sideloaded apps
        collect_heroic_sideload(
            &root,
            &root.join("sideload_apps/library.json"),
            &mut seen,
            &mut games,
        );
    }
    games
}

fn heroic_game_config(root: &Path, app_name: &str) -> (Option<PathBuf>, String) {
    let cfg_path = root.join("GamesConfig").join(format!("{app_name}.json"));
    let Ok(text) = std::fs::read_to_string(&cfg_path) else {
        return (None, String::new());
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return (None, String::new());
    };
    let obj = val.get(app_name).unwrap_or(&val);
    let prefix = obj
        .get("winePrefix")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    let args = obj
        .get("launcherArgs")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (prefix, args)
}

fn collect_heroic_map(
    root: &Path,
    path: &Path,
    store_label: &str,
    seen: &mut Vec<String>,
    out: &mut Vec<ImportedGame>,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    for (key, item) in map {
        if item.get("is_dlc").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let app_name = item
            .get("app_name")
            .and_then(|v| v.as_str())
            .unwrap_or(&key);
        let source_key = format!("heroic:{app_name}");
        if seen.contains(&source_key) {
            continue;
        }
        let Some(install_path) = item.get("install_path").and_then(|v| v.as_str()).map(PathBuf::from) else {
            continue;
        };
        if !install_path.is_dir() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(app_name)
            .to_string();
        let platform = item.get("platform").and_then(|v| v.as_str()).unwrap_or("Windows");
        let native = platform.eq_ignore_ascii_case("linux");
        let exe_rel = item
            .get("executable")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let exe = if !exe_rel.is_empty() {
            let p = Path::new(exe_rel);
            let full = if p.is_absolute() {
                p.to_path_buf()
            } else {
                install_path.join(p)
            };
            if full.is_file() {
                full
            } else if let Some((found, _)) = pick_game_exe(&install_path, &title, !native) {
                found
            } else {
                continue;
            }
        } else if let Some((found, _)) = pick_game_exe(&install_path, &title, !native) {
            found
        } else {
            continue;
        };

        let (prefix, cfg_args) = heroic_game_config(root, app_name);
        let args = item
            .get("launch_parameters")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or(cfg_args);

        seen.push(source_key.clone());
        out.push(ImportedGame {
            name: title,
            exe,
            native,
            prefix,
            args,
            source: store_label.into(),
            source_key,
            steam_appid: None,
        });
    }
}

fn collect_heroic_installed_list(
    root: &Path,
    path: &Path,
    store_label: &str,
    seen: &mut Vec<String>,
    out: &mut Vec<ImportedGame>,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let arr = val
        .get("installed")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array());
    let Some(items) = arr else {
        return;
    };
    for item in items {
        let Some(app_name) = item.get("appName").or_else(|| item.get("app_name")).and_then(|v| v.as_str()) else {
            continue;
        };
        let source_key = format!("heroic:{app_name}");
        if seen.contains(&source_key) {
            continue;
        }
        let Some(install_path) = item.get("install_path").and_then(|v| v.as_str()).map(PathBuf::from) else {
            continue;
        };
        if !install_path.is_dir() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(app_name)
            .to_string();
        let platform = item.get("platform").and_then(|v| v.as_str()).unwrap_or("windows");
        let native = platform.eq_ignore_ascii_case("linux");
        let Some((exe, nat)) = pick_game_exe(&install_path, &title, !native) else {
            continue;
        };
        let (prefix, args) = heroic_game_config(root, app_name);
        seen.push(source_key.clone());
        out.push(ImportedGame {
            name: title,
            exe,
            native: nat,
            prefix,
            args,
            source: store_label.into(),
            source_key,
            steam_appid: None,
        });
    }
}

fn collect_heroic_sideload(
    root: &Path,
    path: &Path,
    seen: &mut Vec<String>,
    out: &mut Vec<ImportedGame>,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let Some(items) = val.get("games").and_then(|v| v.as_array()) else {
        return;
    };
    for item in items {
        let Some(app_name) = item.get("app_name").and_then(|v| v.as_str()) else {
            continue;
        };
        let source_key = format!("heroic:{app_name}");
        if seen.contains(&source_key) {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(app_name)
            .to_string();
        let Some(exe_str) = item
            .get("install")
            .and_then(|i| i.get("executable"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        let exe = PathBuf::from(exe_str);
        if !exe.is_file() {
            continue;
        }
        let platform = item
            .get("install")
            .and_then(|i| i.get("platform"))
            .and_then(|v| v.as_str())
            .unwrap_or("Windows");
        let native = platform.eq_ignore_ascii_case("linux");
        let (prefix, args) = heroic_game_config(root, app_name);
        seen.push(source_key.clone());
        out.push(ImportedGame {
            name: title,
            exe,
            native,
            prefix,
            args,
            source: "Heroic (Sideload)".into(),
            source_key,
            steam_appid: None,
        });
    }
}

// ---------- Faugus ----------

pub fn faugus_games_file() -> Option<PathBuf> {
    let home = crate::paths::home();
    [
        home.join(".local/share/faugus-launcher/games.json"),
        home.join(".config/faugus-launcher/games.json"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

pub fn discover_faugus() -> Vec<ImportedGame> {
    let Some(path) = faugus_games_file() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    parse_faugus_games(&text)
}

fn parse_faugus_games(text: &str) -> Vec<ImportedGame> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for item in items {
        if item.get("hidden").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let Some(exe_str) = item.get("path").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        if exe_str.is_empty() {
            continue;
        }
        let exe = PathBuf::from(exe_str);
        if !exe.is_file() {
            continue;
        }
        let gameid = item.get("gameid").and_then(|v| v.as_str()).unwrap_or("");
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                exe.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "Faugus game".into());
        let source_key = if gameid.is_empty() {
            format!("faugus:{}", exe.display())
        } else {
            format!("faugus:{gameid}")
        };
        if seen.contains(&source_key) {
            continue;
        }
        // Faugus always runs Windows games through umu/Proton; exes get a Proton prefix.
        let native = exe
            .extension()
            .map(|e| !e.eq_ignore_ascii_case("exe"))
            .unwrap_or(true);
        let prefix = item
            .get("prefix")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir());
        let args = item
            .get("game_arguments")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        seen.push(source_key.clone());
        out.push(ImportedGame {
            name: title,
            exe,
            native,
            prefix,
            args,
            source: "Faugus".into(),
            source_key,
            steam_appid: None,
        });
    }
    out
}

// ---------- Lutris ----------

/// Lutris keeps its real library in a SQLite database (`pga.db`); the per-game
/// YAML files next to it only carry the launch details (exe, args, prefix).
/// Lutris is often run as a Flatpak, so both data roots are probed.
pub fn lutris_db_file() -> Option<PathBuf> {
    let home = crate::paths::home();
    [
        home.join(".local/share/lutris/pga.db"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/pga.db"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn lutris_config_dirs() -> Vec<PathBuf> {
    let home = crate::paths::home();
    vec![
        home.join(".config/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/config/lutris/games"),
    ]
}

pub fn discover_lutris() -> Vec<ImportedGame> {
    let Some(path) = lutris_db_file() else {
        return Vec::new();
    };
    let Ok(db) = crate::sqlite::Db::open(&path) else {
        return Vec::new();
    };
    let Ok(games) = db.table("games") else {
        return Vec::new();
    };
    parse_lutris_games(&games, &lutris_config_dirs())
}

/// One `section.key: value` map out of a small Lutris YAML config. Enough for
/// the launch details; no YAML dependency, and no nested structures needed.
fn parse_lutris_yaml(text: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut section = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let body = line.trim();
        let Some((key, value)) = body.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if !indented {
            section = key.to_string();
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value)
            .to_string();
        out.insert(format!("{section}.{key}"), value);
    }
    out
}

fn read_lutris_config(dirs: &[PathBuf], configpath: &str) -> std::collections::HashMap<String, String> {
    if configpath.is_empty() {
        return std::collections::HashMap::new();
    }
    for dir in dirs {
        let path = dir.join(format!("{configpath}.yml"));
        if let Ok(text) = std::fs::read_to_string(path) {
            return parse_lutris_yaml(&text);
        }
    }
    std::collections::HashMap::new()
}

/// Splits a command line the way Lutris stores it in `game.args` (single value,
/// already space separated) - kept as-is so the caller adds it verbatim.
fn parse_lutris_games(games: &crate::sqlite::Table, config_dirs: &[PathBuf]) -> Vec<ImportedGame> {
    use crate::sqlite::Value;
    let col = |name: &str| games.column(name);
    let text = |row: &[Value], name: &str| -> String {
        col(name)
            .and_then(|i| row.get(i))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let number = |row: &[Value], name: &str| -> i64 {
        col(name)
            .and_then(|i| row.get(i))
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
    };

    let mut out = Vec::new();
    let mut seen = Vec::new();
    let installed_col = col("installed");
    for (index, row) in games.rows().iter().enumerate() {
        // A schema without `installed` predates the flag; treat it as installed.
        let installed = installed_col
            .and_then(|i| row.get(i))
            .and_then(|v| v.as_i64())
            .unwrap_or(1);
        if number(row, "hidden") != 0 || installed == 0 {
            continue;
        }
        let runner = text(row, "runner").to_lowercase();
        let native = match runner.as_str() {
            "wine" | "winesteam" => false,
            "linux" => true,
            // Emulators, ScummVM and store runners need their own launch path.
            _ => continue,
        };
        let name = {
            let name = text(row, "name");
            if name.is_empty() {
                continue;
            }
            name
        };
        let configpath = text(row, "configpath");
        let cfg = read_lutris_config(config_dirs, &configpath);
        // The database often has an empty `executable`; the YAML always has it.
        let exe = [text(row, "executable"), cfg.get("game.exe").cloned().unwrap_or_default()]
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .find(|p| p.is_file());
        let Some(exe) = exe else {
            continue;
        };
        let prefix = ["game.prefix", "wine.prefix"]
            .into_iter()
            .filter_map(|key| cfg.get(key))
            .map(PathBuf::from)
            .find(|p| p.is_dir());
        let args = cfg.get("game.args").cloned().unwrap_or_default().trim().to_string();
        let id = games
            .rowid(index)
            .or_else(|| games.column("id").and_then(|i| row.get(i)).and_then(|v| v.as_i64()))
            .unwrap_or(index as i64);
        let source_key = format!("lutris:{id}");
        if seen.contains(&source_key) {
            continue;
        }
        seen.push(source_key.clone());
        out.push(ImportedGame {
            name,
            exe,
            native,
            prefix,
            args,
            source: "Lutris".into(),
            source_key,
            steam_appid: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_lutris_games_from_the_database_and_its_config() {
        let dir = std::env::temp_dir().join(format!("igloo-lutris-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let wine_exe = dir.join("Black Mesa/bms.exe");
        std::fs::create_dir_all(wine_exe.parent().unwrap()).unwrap();
        std::fs::write(&wine_exe, b"MZ").unwrap();
        let native_exe = dir.join("native/run.sh");
        std::fs::create_dir_all(native_exe.parent().unwrap()).unwrap();
        std::fs::write(&native_exe, b"#!/bin/sh\n").unwrap();
        let prefix = dir.join("prefix");
        std::fs::create_dir_all(&prefix).unwrap();
        // Wine entry: the databases's executable is empty, the YAML has it.
        std::fs::write(
            cfg_dir.join("black-mesa-1.yml"),
            format!(
                "game:\n  args: '-windowed'\n  exe: {}\n  prefix: {}\nsystem:\n  prefix_command: firejail --net=none\nwine:\n  version: GE-Proton11-7-x86_64\n",
                wine_exe.display(),
                prefix.display()
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("native-game-2.yml"),
            format!("game:\n  args: ''\n  exe: {}\n", native_exe.display()),
        )
        .unwrap();

        let db_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/lutris.db");
        let db = crate::sqlite::Db::open(&db_path).unwrap();
        let games = db.table("games").unwrap();
        let imported = parse_lutris_games(&games, &[cfg_dir]);

        // Hidden and not-installed rows are dropped.
        assert_eq!(imported.len(), 2);
        let wine = imported.iter().find(|g| g.name == "Black mesa").unwrap();
        assert!(!wine.native);
        assert_eq!(wine.exe, wine_exe);
        assert_eq!(wine.prefix.as_deref(), Some(prefix.as_path()));
        assert_eq!(wine.args, "-windowed");
        assert_eq!(wine.source, "Lutris");
        assert_eq!(wine.source_key, "lutris:1");
        // `linux` runner games are native and need no prefix.
        let native = imported.iter().find(|g| g.name == "Native game").unwrap();
        assert!(native.native);
        assert!(native.prefix.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads the Lutris library that is actually installed on this machine.
    #[test]
    #[ignore]
    fn reads_the_real_lutris_library() {
        let db_path = lutris_db_file().expect("Lutris pga.db should exist on this host");
        let db = crate::sqlite::Db::open(&db_path).expect("pga.db should open");
        let games = db.table("games").expect("games table");
        let imported = parse_lutris_games(&games, &lutris_config_dirs());
        for g in &imported {
            println!(
                "{} | {} | {} | prefix={:?} | args={:?}",
                g.name,
                g.exe.display(),
                if g.native { "native" } else { "proton" },
                g.prefix.as_deref().map(|p| p.display().to_string()),
                g.args
            );
        }
        assert!(!games.rows().is_empty(), "the real database should have rows");
        println!("Lutris: {} rows, {} importable", games.rows().len(), imported.len());
    }

    #[test]
    fn lutris_yaml_reader_takes_only_top_level_keys() {
        let cfg = parse_lutris_yaml(
            "game:\n  exe: /games/a.exe\n  args: --fullscreen\nwine:\n  prefix: /prefixes/a\n  version: GE\n",
        );
        assert_eq!(cfg.get("game.exe").map(String::as_str), Some("/games/a.exe"));
        assert_eq!(cfg.get("game.args").map(String::as_str), Some("--fullscreen"));
        assert_eq!(cfg.get("wine.prefix").map(String::as_str), Some("/prefixes/a"));
        assert!(cfg.get("wine").is_none());
    }

    #[test]
    fn parses_faugus_games_json() {
        let dir = std::env::temp_dir().join(format!("launcher-faugus-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game_dir = dir.join("fnaf1");
        std::fs::create_dir_all(&game_dir).unwrap();
        let exe = game_dir.join("FiveNightsatFreddys.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        let prefix = dir.join("prefix");
        std::fs::create_dir_all(&prefix).unwrap();

        let json = serde_json::json!([
            {
                "gameid": "fnaf-1",
                "title": "FNAF 1",
                "path": exe.display().to_string(),
                "prefix": prefix.display().to_string(),
                "launch_arguments": "",
                "game_arguments": "-windowed",
                "hidden": false
            },
            {
                "gameid": "secret",
                "title": "Hidden Game",
                "path": exe.display().to_string(),
                "prefix": "",
                "hidden": true
            }
        ])
        .to_string();

        let out = parse_faugus_games(&json);
        assert_eq!(out.len(), 1, "hidden game must be skipped");
        assert_eq!(out[0].name, "FNAF 1");
        assert_eq!(out[0].exe, exe);
        assert!(!out[0].native);
        assert_eq!(out[0].prefix.as_ref(), Some(&prefix));
        assert_eq!(out[0].args, "-windowed");
        assert_eq!(out[0].source, "Faugus");
        assert_eq!(out[0].source_key, "faugus:fnaf-1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parses_steam_acf_and_filters_tools() {
        let acf = r#"
"AppState"
{
	"appid"		"108600"
	"name"		"Project Zomboid"
	"installdir"		"ProjectZomboid"
}
"#;
        assert_eq!(parse_acf_field(acf, "appid").as_deref(), Some("108600"));
        assert_eq!(parse_acf_field(acf, "name").as_deref(), Some("Project Zomboid"));
        assert!(!is_steam_runtime_or_tool(Some(108600), "Project Zomboid"));
        assert!(is_steam_runtime_or_tool(Some(1493710), "Proton Experimental"));
        assert!(is_steam_runtime_or_tool(Some(228980), "Steamworks Common Redistributables"));
        assert!(is_steam_runtime_or_tool(Some(4690330), "Legacy Steam Runtime"));
        assert!(is_steam_runtime_or_tool(None, "Legacy Steam Runtime"));
    }

    #[test]
    fn parses_heroic_installed_json_entry() {
        let dir = std::env::temp_dir().join(format!("launcher-heroic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game_dir = dir.join("rocketleague/Binaries/Win64");
        std::fs::create_dir_all(&game_dir).unwrap();
        let exe = game_dir.join("Launcher.exe");
        std::fs::write(&exe, b"MZ").unwrap();

        let installed = dir.join("installed.json");
        let json = serde_json::json!({
            "Sugar": {
                "app_name": "Sugar",
                "executable": "Binaries/Win64/Launcher.exe",
                "install_path": dir.join("rocketleague").display().to_string(),
                "is_dlc": false,
                "platform": "Windows",
                "title": "Rocket League"
            }
        });
        std::fs::write(&installed, json.to_string()).unwrap();

        let mut seen = Vec::new();
        let mut out = Vec::new();
        collect_heroic_map(&dir, &installed, "Heroic (Epic)", &mut seen, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "Rocket League");
        assert_eq!(out[0].exe, exe);
        assert!(!out[0].native);
        assert_eq!(out[0].source, "Heroic (Epic)");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
