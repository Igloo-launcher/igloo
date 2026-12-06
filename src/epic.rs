//! Epic Games Store support through the `legendary` CLI (GPL-3.0, invoked as a
//! subprocess like `umu-run` or `curl`, never linked).
//!
//! It reuses the login the user already has in `~/.config/legendary`, so no
//! re-authentication is needed. Only games the account owns can be downloaded.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpicGame {
    pub app_name: String,
    pub title: String,
    pub installed: bool,
    /// Studio, from the entry's metadata block. Empty when the store omits it.
    pub developer: String,
    /// The folder legendary actually writes (`customAttributes.FolderName`), which is not
    /// always the app name. Falls back to `app_name`.
    pub folder: String,
    /// True when Epic ships a Linux build, so the launcher can show the penguin for it.
    pub native: bool,
    /// Epic's catalog namespace, needed to ask for the store description.
    pub namespace: String,
    /// The catalog item under that namespace. Empty when the store kept it back.
    pub catalog_id: String,
    /// A Linux build exists in `asset_infos`, so the user may pick which one to install.
    pub linux: bool,
}

/// `legendary`'s own config folder, which holds its login.
pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::paths::home().join(".config"))
        .join("legendary")
}

/// legendary's own record of what is installed where.
pub fn installed_file() -> PathBuf {
    config_dir().join("installed.json")
}

/// Copies of the same Epic app that other tools recorded, plus the usual install roots.
fn live_copies(app_name: &str) -> Vec<PathBuf> {
    let home = crate::paths::home();
    let mut out = Vec::new();
    for f in [
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json"),
        home.join(".config/heroic/legendaryConfig/legendary/installed.json"),
    ] {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        for e in records(&doc) {
            if e.get("app_name").and_then(|v| v.as_str()) != Some(app_name) {
                continue;
            }
            if let Some(p) = e.get("install_path").and_then(|v| v.as_str()) {
                out.push(PathBuf::from(p));
            }
        }
    }
    out.push(home.join("Games/Epic").join(app_name));
    out.retain(|p| p.is_dir());
    out
}

/// A tools' install record is a map keyed by app name (legendary and Heroic both write that),
/// but an array is accepted too so a future format change cannot break the repair.
fn records(doc: &serde_json::Value) -> Vec<&serde_json::Value> {
    match doc {
        serde_json::Value::Array(list) => list.iter().collect(),
        serde_json::Value::Object(map) => map.values().collect(),
        _ => Vec::new(),
    }
}

fn record_mut<'a>(
    doc: &'a mut serde_json::Value,
    app_name: &str,
) -> Option<&'a mut serde_json::Value> {
    match doc {
        serde_json::Value::Object(map) => map.get_mut(app_name),
        serde_json::Value::Array(list) => list
            .iter_mut()
            .find(|e| e.get("app_name").and_then(|v| v.as_str()) == Some(app_name)),
        _ => None,
    }
}

/// Points legendary's record at the copy that is actually on disk, so an update can run.
/// A game installed by Heroic (or moved by hand) is the same files legendary would patch,
/// so adopting that folder is what "update" has to mean when legendary's path is stale.
pub fn adopt_install(app_name: &str) -> Result<PathBuf, String> {
    let file = installed_file();
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("Could not read {}: {e}", file.display()))?;
    let mut doc: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("Could not read {}: {e}", file.display()))?;
    let Some(entry) = record_mut(&mut doc, app_name) else {
        return Err("legendary has no install record for it".into());
    };
    let recorded = entry
        .get("install_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !recorded.is_empty() && Path::new(&recorded).is_dir() {
        return Ok(PathBuf::from(recorded));
    }
    let Some(found) = live_copies(app_name).into_iter().next() else {
        return Err("its folder is gone and no other copy was found".into());
    };
    entry["install_path"] = serde_json::Value::String(found.display().to_string());
    let _ = std::fs::copy(&file, file.with_extension("json.bak"));
    crate::paths::write_atomic(
        &file,
        serde_json::to_string_pretty(&doc).unwrap_or(text).as_bytes(),
    )
    .map_err(|e| format!("Could not update legendary's records: {e}"))?;
    Ok(found)
}

/// True when legendary will not trust the files on disk for this game, so an update turns into
/// a full verify pass before it can patch anything. Games imported from another launcher start
/// out this way, which is why their first update looks like it is doing nothing.
pub fn needs_verification(app_name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(installed_file()) else {
        return false;
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    records(&doc)
        .into_iter()
        .find(|r| r.get("app_name").and_then(|v| v.as_str()) == Some(app_name))
        .and_then(|r| r.get("needs_verification"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// What Epic's manifest says a game weighs, plus the build it would give you. Fetched on demand
/// with `legendary info --json`, which is a metadata call and downloads no game files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameInfo {
    /// Compressed transfer size.
    pub download: u64,
    /// Size once it is unpacked on disk.
    pub disk: u64,
    /// Build the store would install right now.
    pub version: String,
    /// Set when Epic hands the install to another launcher (Dragon Age through The EA App,
    /// Ubisoft titles through Ubisoft Connect). legendary refuses those, so the UI must
    /// not offer Install for them.
    pub external: Option<String>,
}

/// Ask legendary for one game's sizes. Slow-ish (a store round trip), so callers run it on a thread.
pub fn game_info(bin: &Path, app_name: &str) -> Result<GameInfo, String> {
    let mut cmd = Command::new(bin);
    cmd.arg("info")
        .arg(app_name)
        .arg("--json")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    crate::paths::restore_input_method(&mut cmd);
    let out = timed_output(cmd, 60).map_err(|e| format!("Could not run legendary: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "legendary could not describe {app_name} (exit {}).",
            out.status.code().unwrap_or(-1)
        ));
    }
    parse_game_info(&String::from_utf8_lossy(&out.stdout))
}

/// Pull `manifest.download_size` / `manifest.disk_size` and `game.version` out of the JSON.
fn parse_game_info(text: &str) -> Result<GameInfo, String> {
    let doc: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("legendary sent unreadable JSON: {e}"))?;
    let manifest = doc.get("manifest").ok_or_else(|| {
        "legendary did not include a manifest for this game.".to_string()
    })?;
    let num = |key: &str| manifest.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
    Ok(GameInfo {
        download: num("download_size"),
        disk: num("disk_size"),
        version: doc
            .get("game")
            .and_then(|g| g.get("version"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        external: doc
            .get("game")
            .and_then(|g| g.get("external_activation"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string()),
    })
}

/// Whether a login already exists (so the download section works with no setup).
pub fn logged_in() -> bool {
    config_dir().join("user.json").is_file()
}

pub fn account() -> Option<String> {
    let text = std::fs::read_to_string(config_dir().join("user.json")).ok()?;
    field_str(&text, "displayName")
}

/// The page legendary's own CLI opens for web sign-in; it ends on a JSON snippet
/// holding the `authorizationCode` that `legendary auth --code` exchanges.
pub const LOGIN_URL: &str = "https://legendary.gl/epiclogin";

/// Where saved Epic logins live, one file per account (the full legendary user.json).
pub fn accounts_dir() -> PathBuf {
    crate::paths::data_root().join("epic-accounts")
}

/// Accepts whatever the sign-in page hands over: the bare code, the whole JSON
/// snippet, or a URL carrying `authorizationCode=` as a query parameter.
pub fn extract_code(paste: &str) -> Result<String, String> {
    let s = paste.trim();
    if s.is_empty() {
        return Err("Paste the code the Epic page shows after logging in.".to_string());
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(s) {
        if let Some(c) = v.get("authorizationCode").and_then(|c| c.as_str()) {
            return Ok(c.to_string());
        }
    }
    if let Some(pos) = s.find("authorizationCode=") {
        let rest = &s[pos + "authorizationCode=".len()..];
        let end = rest.find(['&', ' ', '"']).unwrap_or(rest.len());
        let c = &rest[..end];
        if !c.is_empty() {
            return Ok(c.to_string());
        }
    }
    let bare = s.trim_matches('"');
    if !bare.is_empty() && bare.len() > 8 && !bare.contains(char::is_whitespace) {
        return Ok(bare.to_string());
    }
    Err(
        "That does not look like the sign-in code. Copy the whole JSON snippet the page shows."
            .to_string(),
    )
}

/// Runs `legendary auth --code`; exchanges the web code for a saved login.
pub fn auth_with_code(bin: &Path, code: &str) -> Result<(), String> {
    let mut cmd = Command::new(bin);
    cmd.args(["auth", "--code", code]).env("NO_COLOR", "1");
    let out = timed_output(cmd, 90).map_err(|e| format!("Could not run legendary: {e}"))?;
    if !out.status.success() {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let last = text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(last.trim().to_string());
    }
    Ok(())
}

/// Runs `legendary auth --delete`; removes the current login.
pub fn auth_delete(bin: &Path) -> Result<(), String> {
    let mut cmd = Command::new(bin);
    cmd.args(["auth", "--delete"]).env("NO_COLOR", "1");
    let out = timed_output(cmd, 60).map_err(|e| format!("Could not run legendary: {e}"))?;
    if !out.status.success() {
        return Err("legendary refused to remove the current login.".to_string());
    }
    Ok(())
}

/// The raw legendary login data, for backups while a new sign-in is in flight.
pub fn current_user_json() -> Option<String> {
    std::fs::read_to_string(config_dir().join("user.json")).ok()
}

/// Restores a login saved by [`current_user_json`]; used when a new sign-in fails
/// so the previous account is not lost.
pub fn restore_user_json(text: &str) {
    let _ = crate::paths::write_atomic(&config_dir().join("user.json"), text.as_bytes());
}

/// Saves the current login as a named account file. Returns the display name.
pub fn save_current_account() -> Result<String, String> {
    let text = current_user_json().ok_or("There is no login to save.")?;
    let name = field_str(&text, "displayName").unwrap_or_default();
    let id = field_str(&text, "account_id");
    let label = if name.is_empty() {
        id.clone().unwrap_or_else(|| "account".to_string())
    } else {
        name.clone()
    };
    let dir = accounts_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {dir:?}: {e}"))?;
    let mut file = dir.join(format!("{}.json", crate::paths::slug(&label)));
    // Every re-login of the same Epic account carries fresh tokens, so the raw
    // JSON never compares equal twice; identity is the account id. Overwrite the
    // file the login already sits in, whatever name it was saved under, and only
    // pick a suffixed name when a DIFFERENT account claims the same display name.
    if let Some(id) = id.as_deref().filter(|id| !id.is_empty()) {
        let same = list_accounts()
            .into_iter()
            .find(|(_, _, existing)| existing == id)
            .map(|(slug, _, _)| slug);
        if let Some(slug) = same {
            file = dir.join(format!("{slug}.json"));
        } else if file.is_file() {
            let suffix = id.get(0..8).unwrap_or(id).to_ascii_lowercase();
            file = dir.join(format!("{}.{}.json", crate::paths::slug(&label), suffix));
        }
    }
    crate::paths::write_atomic(&file, text.as_bytes())
        .map_err(|e| format!("Could not save the account: {e}"))?;
    Ok(if name.is_empty() { label } else { name })
}

/// The display names of every saved Epic login.
/// Every saved Epic login as (file slug, display name, account id); the display
/// name comes from the login data itself so the menu shows `PlayerThree`, not
/// the lowercased file name.
pub fn list_accounts() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(accounts_dir()) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            if let Some(slug) = fname.strip_suffix(".json") {
                if slug == "current" {
                    continue;
                }
                let path = accounts_dir().join(&fname);
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let display = field_str(&text, "displayName")
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| slug.to_string());
                let id = field_str(&text, "account_id").unwrap_or_default();
                let modified = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push((slug.to_string(), display, id, modified));
            }
        }
    }
    out.sort();
    dedupe_accounts(out)
}

/// One login means one menu row: collapse entries sharing an account id,
/// keeping the newest file (it holds the freshest tokens). Files with no id
/// at all stay as-is; they carry no identity to collapse by.
fn dedupe_accounts(
    entries: Vec<(String, String, String, u64)>,
) -> Vec<(String, String, String)> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut deduped: Vec<(String, String, String, u64)> = Vec::new();
    for (slug, display, id, modified) in entries {
        if id.is_empty() {
            deduped.push((slug, display, id, modified));
            continue;
        }
        match seen.get(&id) {
            Some(&i) => {
                if modified > deduped[i].3 {
                    deduped[i].0 = slug;
                    deduped[i].3 = modified;
                }
            }
            None => {
                seen.insert(id.clone(), deduped.len());
                deduped.push((slug, display, id, modified));
            }
        }
    }
    deduped
        .into_iter()
        .map(|(slug, display, id, _)| (slug, display, id))
        .collect()
}

/// The Epic account id of the login legendary currently holds.
pub fn current_account_id() -> Option<String> {
    let text = current_user_json()?;
    field_str(&text, "account_id")
}

/// Puts a saved login back into legendary's config so it becomes the active one.
pub fn switch_account(slug: &str) -> Result<(), String> {
    let file = accounts_dir().join(format!("{slug}.json"));
    let text =
        std::fs::read_to_string(&file).map_err(|_| "That account is not saved any more.")?;
    crate::paths::write_atomic(&config_dir().join("user.json"), text.as_bytes())
        .map_err(|e| format!("Could not switch the login: {e}"))?;
    // Entitlements are per account; a stale cache would confuse the next read.
    let _ = std::fs::remove_file(config_dir().join("entitlements.json"));
    Ok(())
}

/// Finds the `legendary` binary: an explicit path first, then `PATH`, then the
/// places `pipx` and `pip --user` install it.
pub fn find(override_path: &str) -> Option<PathBuf> {
    let t = override_path.trim();
    if !t.is_empty() {
        let p = PathBuf::from(t);
        if p.is_file() {
            return Some(p);
        }
    }
    for name in ["legendary", "legendary-gl"] {
        if let Some(p) = crate::runner::which(name) {
            return Some(p);
        }
    }
    // Inside a Flatpak the host home is visible, so these paths can point at a
    // legendary that cannot actually work: its interpreter and its config live
    // outside the runtime, so every read stalls until the timeout and then
    // fails. Refuse them there instead of spinning for three minutes; a
    // legendary installed inside the sandbox still resolves through PATH above.
    if std::env::var_os("FLATPAK_ID").is_some() {
        return None;
    }
    let home = crate::paths::home();
    [
        home.join(".local/bin/legendary"),
        home.join(".local/share/pipx/venvs/legendary-gl/bin/legendary"),
        home.join(".local/pipx/venvs/legendary-gl/bin/legendary"),
        PathBuf::from("/usr/local/bin/legendary"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// App ids epic has already installed, read from legendary's own record.
pub fn installed() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(config_dir().join("installed.json")) else {
        return Vec::new();
    };
    let mut out: Vec<String> = all_field_strs(&text, "app_name");
    out.sort();
    out.dedup();
    out
}

/// Runs a command with a hard deadline. Legendary has no network timeout of its
/// own, so a dead Epic endpoint can leave it hanging for minutes; this stops it
/// and hands back a failure the caller can show instead of spinning forever.
fn timed_output(mut cmd: Command, secs: u64) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    // Drain the pipes on their own threads so a chatty child cannot block on a
    // full pipe while we watch the clock.
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(status) = child.try_wait()? {
            let stdout = out_handle.join().unwrap_or_default();
            let stderr = err_handle.join().unwrap_or_default();
            return Ok(std::process::Output { status, stdout, stderr });
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _stdout = out_handle.join().unwrap_or_default();
            let mut stderr = err_handle.join().unwrap_or_default();
            if !stderr.is_empty() {
                stderr.push(b'\n');
            }
            stderr.extend_from_slice(
                b"legendary did not answer in time and was stopped. Try again in a minute.\n",
            );
            return Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(1),
                stdout: Vec::new(),
                stderr,
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Lists every game the account can install. `legendary` reads its cached
/// manifests, so this does not download anything.
pub fn owned_games(bin: &Path) -> Result<Vec<EpicGame>, String> {
    let mut cmd = Command::new(bin);
    cmd.args(["list-games", "--json"]).env("NO_COLOR", "1");
    let out = timed_output(cmd, 180).map_err(|e| format!("Could not run legendary: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        return Err(format!("legendary list-games failed: {}", last.trim()));
    }
    let mut games = parse_games_json(&String::from_utf8_lossy(&out.stdout), &installed());
    let native = heroic_native_flags();
    for g in &mut games {
        g.native = native.get(&g.app_name).copied().unwrap_or(false);
    }
    Ok(games)
}

/// Heroic records whether each Epic title has a Linux build (`is_linux_native`) in its store
/// cache. legendary's own listing does not carry that, so borrow it from the cache Heroic
/// already wrote. Missing or unreadable caches just mean "assume Windows".
fn heroic_native_flags() -> std::collections::HashMap<String, bool> {
    let mut out = std::collections::HashMap::new();
    for root in [
        crate::paths::home().join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        crate::paths::home().join(".config/heroic"),
    ] {
        let path = root.join("store_cache").join("legendary_library.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(list) = v.get("library").and_then(|l| l.as_array()) else {
            continue;
        };
        for item in list {
            let (Some(app), Some(native)) = (
                item.get("app_name").and_then(|s| s.as_str()),
                item.get("is_linux_native").and_then(|b| b.as_bool()),
            ) else {
                continue;
            };
            out.insert(app.to_string(), native);
        }
    }
    out
}

/// Reads Heroic's cached copy of the Epic library. When Epic's launcher API is
/// erroring (it has handed out 500s for whole days), `legendary list-games` cannot
/// list anything, but Heroic already saved the whole shelf in
/// `store_cache/legendary_library.json`; borrowing it keeps the Stores page alive
/// until Epic recovers. The cache lacks `catalog_item_id`, so store descriptions
/// fall back to the honest copy for cache-sourced entries.
pub fn heroic_library_cache() -> Result<Vec<EpicGame>, String> {
    let mut last_err = "No cached Epic library was found. Try again when Epic's servers are back.".to_string();
    for root in [
        crate::paths::home().join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        crate::paths::home().join(".config/heroic"),
    ] {
        let path = root.join("store_cache").join("legendary_library.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let games = parse_heroic_library(&text, &installed());
        if !games.is_empty() {
            return Ok(games);
        }
        last_err = format!("Heroic's library cache could not be read ({path:?}).");
    }
    Err(last_err)
}

/// Maps Heroic's `store_cache/legendary_library.json` into `EpicGame`s. It is a
/// different shape from legendary's own listing: `folder_name` is a direct field,
/// there is no `asset_infos` (so no catalog id and no platform list).
pub fn parse_heroic_library(text: &str, installed_names: &[String]) -> Vec<EpicGame> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(list) = v.get("library").and_then(|l| l.as_array()) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|e| {
            let app_name = e.get("app_name")?.as_str()?.to_string();
            let title = e
                .get("title")
                .and_then(|s| s.as_str())
                .unwrap_or(&app_name)
                .to_string();
            let folder = e
                .get("folder_name")
                .and_then(|s| s.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&app_name)
                .to_string();
            Some(EpicGame {
                app_name: app_name.clone(),
                title,
                installed: installed_names.contains(&app_name),
                developer: e
                    .get("developer")
                    .and_then(|s| s.as_str())
                    .unwrap_or_default()
                    .to_string(),
                folder,
                native: e
                    .get("is_linux_native")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
                namespace: e
                    .get("namespace")
                    .and_then(|s| s.as_str())
                    .unwrap_or_default()
                    .to_string(),
                catalog_id: String::new(),
                linux: false,
            })
        })
        .collect()
}

/// An installed Epic game, as `legendary list-installed --json` reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstalledGame {
    pub app_name: String,
    pub title: String,
    pub version: String,
    pub size: u64,
    pub path: std::path::PathBuf,
    /// The game's launcher exe inside `path`, when legendary reports one.
    pub exe: Option<std::path::PathBuf>,
    pub platform: String,
}

/// Reads what is installed right now, with sizes, versions and launch paths.
pub fn installed_info(bin: &Path) -> Vec<InstalledGame> {
    let mut c = Command::new(bin);
    c.args(["list-installed", "--json"]).env("NO_COLOR", "1");
    crate::paths::restore_input_method(&mut c);
    let out = match timed_output(c, 120) {
        Ok(out) => out,
        Err(_) => return Vec::new(),
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_installed_json(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_installed_json(text: &str) -> Vec<InstalledGame> {
    let mut games = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, ch) in text.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let obj = &text[start..=i];
                    if let Some(app_name) = field_str(obj, "app_name") {
                        let title = field_str(obj, "title")
                            .filter(|t| !t.trim().is_empty())
                            .unwrap_or_else(|| app_name.clone());
                        let path = field_str(obj, "install_path")
                            .map(std::path::PathBuf::from)
                            .unwrap_or_default();
                        let exe = field_str(obj, "executable")
                            .filter(|e| !e.is_empty())
                            .map(|e| path.join(e));
                        games.push(InstalledGame {
                            app_name,
                            title,
                            version: field_str(obj, "version").unwrap_or_default(),
                            size: field_u64(obj, "install_size").unwrap_or(0),
                            path,
                            exe,
                            platform: field_str(obj, "platform").unwrap_or_default(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    games.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    games
}

/// Asks Epic whether an installed game has a newer build, WITHOUT touching local files.
///
/// `legendary list-installed --check-updates` only compares the installed version string
/// against the remote manifest version. It never hashes the install, so it stays fast even
/// for a 40 GB game. (`legendary update` by contrast may verify every local file first when a
/// game was adopted from another launcher, which is why it must never run under a silent
/// "checking" label.) We read the TEXT output because the `--json` form in 0.21.1 carries no
/// update flag. Returns `Ok(Some(latest_version))` when an update exists, `Ok(None)` when the
/// game is current.
pub fn check_update(bin: &Path, app_name: &str) -> Result<Option<String>, String> {
    let mut c = Command::new(bin);
    c.args(["list-installed", "--check-updates"])
        .env("NO_COLOR", "1");
    crate::paths::restore_input_method(&mut c);
    let out = timed_output(c, 60).map_err(|e| format!("Could not run legendary: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        return Err(format!("legendary could not check for updates: {}", last.trim()));
    }
    // legendary prints the listing to stdout and its log lines to stderr; scan both.
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(parse_check_updates(&text, app_name))
}

/// Finds the "Update available! … Latest: X" line that follows this game's listing line.
/// `legendary list-installed --check-updates` prints, per game:
/// ` * Rocket League® (App name: Sugar | Version: … | Platform: Windows | 40.67 GiB)`
/// `  -> Update available! Installed: …, Latest: ++Prime+Update60.1-CL-533021`
/// The second line is present only when an update exists. Returns the latest version then.
fn parse_check_updates(text: &str, app_name: &str) -> Option<String> {
    let mut in_app = false;
    for line in text.lines() {
        if line.contains(" (App name: ") {
            // A new game listing line: are we now looking at the one we want?
            in_app = app_line_names(line, app_name);
            continue;
        }
        if in_app {
            if let Some(rest) = line.split_once("Update available!").map(|(_, r)| r) {
                let latest = rest
                    .split_once("Latest:")
                    .map(|(_, v)| v.trim().trim_end_matches(')').trim())
                    .filter(|v| !v.is_empty())
                    .unwrap_or("a new build");
                return Some(latest.to_string());
            }
        }
    }
    None
}

/// True when a listing line's `App name: <x>` field is exactly `app_name` (not a prefix like
/// `Sugar` vs `SugarDLC`): the field ends at ` |` or `)`.
fn app_line_names(line: &str, app_name: &str) -> bool {
    let Some(after) = line.split_once("App name: ").map(|(_, r)| r) else {
        return false;
    };
    let name = after
        .split(['|', ')'])
        .next()
        .map(str::trim)
        .unwrap_or("");
    name == app_name
}

/// `legendary update` only fetches what changed; it is a no-op when the build is current.
pub fn update_cmd(bin: &Path, app_name: &str) -> Command {
    let mut c = Command::new(bin);
    c.args([
        "update",
        app_name,
        "--yes",
        "--skip-dlcs",
        "--disable-sdl",
        "--disable-cloud",
    ])
    .env("NO_COLOR", "1")
    .env("PYTHONUNBUFFERED", "1");
    crate::paths::restore_input_method(&mut c);
    c
}

/// `legendary uninstall` deletes the game's files and its records. `--yes` skips the prompt.
pub fn uninstall_cmd(bin: &Path, app_name: &str) -> Command {
    let mut c = Command::new(bin);
    c.args(["uninstall", app_name, "--yes"])
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    crate::paths::restore_input_method(&mut c);
    c
}

/// Relocates an installed game to another folder, **including a different drive**.
///
/// `legendary move` alone cannot do this: it uses Python's `os.rename`, which fails with
/// `EXDEV` across filesystems (it literally prints "Moving to a different drive is not
/// supported"). So we move the folder ourselves with `mv` (which copies-then-unlinks across
/// devices) and then run `legendary move <app> <base> --skip-move`, which only rewrites
/// legendary's own records to point at the new location. `src` is the game's current install
/// path; the folder keeps its name under `base`, matching how legendary computes the path.
///
/// Paths are passed to `bash` as positional args ($1..$4), never interpolated into the
/// script, so spaces or odd characters in a path cannot break or inject into the command.
pub fn move_cmd(bin: &Path, app_name: &str, src: &Path, base: &Path) -> Command {
    let script = r#"
set -eu
src="$1"; base="$2"; leg="$3"; app="$4"
if [ ! -d "$src" ]; then
  echo "ERROR: the game folder $src no longer exists." >&2; exit 1
fi
folder="$(basename "$src")"
dst="$base/$folder"
if [ "$src" = "$dst" ]; then
  echo "ERROR: the game is already in $base. Pick a different drive or folder." >&2; exit 1
fi
if [ -e "$dst" ]; then
  echo "ERROR: $dst already exists. Remove or rename it first." >&2; exit 1
fi
mkdir -p "$base"
echo "Moving $folder to $base (this copies across drives, so it can take a while)..."
mv -- "$src" "$dst"
echo "Files moved. Updating legendary's records..."
"$leg" move "$app" "$base" --skip-move
echo "Done."
"#;
    let mut c = Command::new("bash");
    c.arg("-c")
        .arg(script)
        .arg("bash") // $0
        .arg(src.as_os_str())
        .arg(base.as_os_str())
        .arg(bin.as_os_str())
        .arg(app_name)
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    crate::paths::restore_input_method(&mut c);
    c
}

/// Hands a title Epic delegates (The EA App, Ubisoft Connect) to that launcher.
///
/// legendary cannot download these itself; it refuses and exits 0. What it can do is
/// ask the third-party launcher to activate or run the game, which is the same route
/// Heroic takes (`--origin` for EA, `--ubisoft` for Ubisoft).
pub fn activate_cmd(bin: &Path, app_name: &str, launcher: &str) -> Command {
    let flag = if launcher.to_lowercase().contains("ubisoft") {
        "--ubisoft"
    } else {
        "--origin"
    };
    let mut c = Command::new(bin);
    c.args(["launch", app_name, flag])
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    crate::paths::restore_input_method(&mut c);
    c
}

/// Where the third-party launcher can be downloaded when it is not installed.
pub fn launcher_download_url(launcher: &str) -> &'static str {
    if launcher.to_lowercase().contains("ubisoft") {
        "https://www.ubisoft.com/en-us/ubisoft-connect"
    } else {
        "https://www.ea.com/ea-app"
    }
}

/// The install job for one game: base path plus a minimal, quiet install
/// (no DLCs, no SDL wrapper, no cloud step) so a test download stays small.
pub fn install_cmd(bin: &Path, app_name: &str, base: &Path, platform: &str) -> Command {
    let mut c = Command::new(bin);
    c.arg("install")
        .arg(app_name)
        .arg("--base-path")
        .arg(base)
        .args(["--yes", "--skip-dlcs", "--disable-sdl", "--disable-cloud"])
        .arg("--platform")
        .arg(if platform.eq_ignore_ascii_case("linux") { "Linux" } else { "Windows" })
        .env("NO_COLOR", "1")
        .env("PYTHONUNBUFFERED", "1");
    c
}

/// Epic ships its store description only through the catalog service, which needs a token.
/// This is the public launcher client that legendary and Heroic both use; it unlocks public
/// catalog reads and nothing else.
const CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";
const OAUTH_URL: &str =
    "https://account-public-service-prod03.ol.epicgames.com/account/api/oauth/token";
const CATALOG_HOST: &str = "https://catalog-public-service-prod06.ol.epicgames.com";

fn curl(url: &str, extra: &[&str]) -> Result<String, String> {
    let out = Command::new("curl")
        .args(["-sSfL", "--max-time", "15", url])
        .args(extra)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run curl: {e}"))?;
    if !out.status.success() {
        return Err("Epic did not answer.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn client_token() -> Result<String, String> {
    let auth = format!("{CLIENT_ID}:{CLIENT_SECRET}");
    let raw = curl(
        OAUTH_URL,
        &["-u", &auth, "-d", "grant_type=client_credentials"],
    )?;
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("access_token").and_then(|t| t.as_str()).map(str::to_string))
        .ok_or_else(|| "Epic did not hand out a catalog token.".to_string())
}

/// The store description for one catalog item, flattened to plain text.
pub fn description(
    namespace: &str,
    catalog_id: &str,
    title: &str,
    folder: &str,
) -> Result<String, String> {
    if namespace.is_empty() || catalog_id.is_empty() {
        return Err("This game has no catalog entry.".to_string());
    }
    let token = client_token()?;
    let url = format!(
        "{CATALOG_HOST}/catalog/api/shared/namespace/{namespace}/bulk/items?id={catalog_id}&country=US&locale=en-US"
    );
    let raw = curl(&url, &["-H", &format!("Authorization: bearer {token}")])?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| "Epic sent something unreadable.".to_string())?;
    let item = value
        .get(catalog_id)
        .ok_or_else(|| "Epic has no catalog entry for this game.".to_string())?;
    let text = item.get("description").and_then(|v| v.as_str()).unwrap_or("");
    // The catalog's `description` often just echoes the title. The real prose lives in the
    // public store-content product API, keyed by the store page slug, so fall back to it.
    let clean = strip_html(text);
    let echo = clean.eq_ignore_ascii_case(title.trim())
        || clean.eq_ignore_ascii_case(folder.trim())
        || clean.len() < 10;
    if clean.is_empty() || echo {
        store_description(title, folder)
    } else {
        Ok(clean)
    }
}

/// The store page's own "about" text, fetched without a token. The slug is not stored in
/// the catalog, so guess it: the part of the title before any punctuation, kebab-cased
/// (Fall Guys -> fall-guys, "Fallout 2: A Post Nuclear..." -> fallout-2). Both hit.
fn store_description(title: &str, folder: &str) -> Result<String, String> {
    let mut tried: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !tried.contains(&s) {
            tried.push(s);
        }
    };
    let base = title.split(|c: char| c == ':' || c == '-' || c == '(').next().unwrap_or(title);
    push(slug_of(base));
    push(slug_of(title));
    push(slug_of(folder));
    for slug in &tried {
        if let Ok(text) = product_about(slug) {
            return Ok(text);
        }
    }
    Err("Epic did not describe this game.".to_string())
}

/// Kebab-case a name the way Epic's store URLs do: lowercase, word characters joined by
/// single dashes, everything else dropped.
fn slug_of(name: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for word in name.split(|c: char| !c.is_alphanumeric()) {
        if !word.is_empty() {
            parts.push(word.to_lowercase());
        }
    }
    parts.join("-")
}

/// Reads `pages[*]/data/about/shortDescription` (plain prose) or `seo/description` from the
/// public product page. No login, no key.
fn product_about(slug: &str) -> Result<String, String> {
    let url = format!("https://store-content.ak.epicgames.com/api/en-US/content/products/{slug}");
    let raw = curl(&url, &[])?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| "Epic sent something unreadable.".to_string())?;
    let pages = value.get("pages").and_then(|v| v.as_array());
    let pick = |get: &dyn Fn(&serde_json::Value) -> Option<String>| -> Option<String> {
        pages?.iter().find_map(|page| get(page)).filter(|s| !s.trim().is_empty())
    };
    let short = pick(&|page| {
        page.get("data")
            .and_then(|d| d.get("about"))
            .and_then(|a| a.get("shortDescription"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    });
    let seo = pick(&|page| {
        page.get("data")
            .and_then(|d| d.get("seo"))
            .and_then(|a| a.get("description"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    });
    let text = short.or(seo).ok_or_else(|| "No store prose for this game.".to_string())?;
    let clean = strip_html(&text);
    if clean.is_empty() {
        Err("Epic did not describe this game.".to_string())
    } else {
        Ok(clean)
    }
}

/// Epic hands out HTML flavoured text. The page draws plain text, so turn breaks and list
/// items into lines, drop the rest of the markup and decode the few entities that show up.
pub fn strip_html(text: &str) -> String {
    let mut s = text.to_string();
    for (from, to) in [
        ("<br/>", "\n"),
        ("<br />", "\n"),
        ("<br>", "\n"),
        ("</p>", "\n"),
        ("<li>", "\n- "),
        ("</li>", ""),
        ("</ul>", "\n"),
        ("</ol>", "\n"),
    ] {
        s = s.replace(from, to);
    }
    let mut plain = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => {}
            _ => plain.push(c),
        }
    }
    let plain = plain
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let mut lines: Vec<String> = Vec::new();
    for line in plain.lines() {
        let clean = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !clean.is_empty() {
            lines.push(clean);
        }
    }
    lines.join("\n")
}

/// Builds `legendary auth` without `--disable-webview`: with pywebview installed
/// in legendary's venv this opens its own automatic login window (the user signs
/// in inside it; legendary intercepts the exchange code itself - no pasting).
pub fn auth_webview_cmd(bin: &Path) -> Command {
    let mut c = Command::new(bin);
    c.arg("auth").env("NO_COLOR", "1").stdin(Stdio::null());
    c
}

/// Builds `legendary launch <app>` the way Heroic does for Proton: umu-run is
/// passed as the wrapper and `--no-wine` tells legendary that the wrapper brings
/// its own Proton. Legendary resolves the real executable from its metadata and
/// sets the Epic authentication environment the bootstrap exe needs - a direct
/// umu run of `Launcher.exe` without it dies silently right after container setup.
pub fn launch_cmd(bin: &Path, app_name: &str, wrapper: &str) -> Command {
    let mut c = Command::new(bin);
    c.args(["launch", app_name, "--no-wine", "--skip-version-check"]);
    if !wrapper.is_empty() {
        c.arg("--wrapper").arg(wrapper);
    }
    c
}

/// Live transfer numbers, scraped from legendary's own progress log. It prints these
/// once a second while a game downloads or updates:
///
/// ```text
/// [DLManager] INFO: = Progress: 4.21% (142/3372), Running for 00:00:09, ETA: 00:03:11
/// [DLManager] INFO:  - Downloaded: 122.50 MiB, Written: 260.10 MiB
/// [DLManager] INFO:  + Download	- 24.51 MiB/s (raw) / 26.02 MiB/s (decompressed)
/// [DLManager] INFO:  + Disk	- 61.30 MiB/s (write) / 0.00 MiB/s (read)
/// ```
///
/// The lines are separate, so each one is fed into this accumulator as it arrives and the
/// Downloads page paints whatever is known so far. Bytes and bytes-per-second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub percent: f32,
    pub downloaded: u64,
    pub down_speed: f64,
    pub write_speed: f64,
    pub eta_secs: Option<u64>,
    /// legendary is hashing the files already on disk before it can patch them.
    /// It reports no percentages while this runs, so the UI says so instead of idling.
    pub verifying: bool,
}

impl Progress {
    /// Absorb one log line. Returns true when the line carried progress numbers.
    pub fn feed(&mut self, line: &str) -> bool {
        if line.contains("Verifying \"") || line.contains("Verifying large file") {
            self.verifying = true;
            return true;
        }
        if let Some(rest) = after(line, "Progress: ") {
            self.verifying = false;
            if let Some(n) = rest.split('%').next() {
                if let Ok(v) = n.trim().parse::<f32>() {
                    self.percent = v.clamp(0.0, 100.0);
                }
            }
            self.eta_secs = after(rest, "ETA: ").and_then(hms_secs);
            return true;
        }
        if let Some(rest) = after(line, "- Downloaded: ") {
            if let Some(mib) = rest.split(" MiB").next().and_then(|n| n.trim().parse::<f64>().ok()) {
                self.downloaded = (mib * 1024.0 * 1024.0) as u64;
            }
            return true;
        }
        if line.contains("+ Download") {
            // "24.51 MiB/s (raw) / 26.02 MiB/s (decompressed)". Heroic reports the
            // decompressed figure too, so that is the one worth showing.
            let rates = mib_rates(line);
            if let Some(v) = rates.last().or(rates.first()) {
                self.down_speed = *v;
            }
            return true;
        }
        if line.contains("+ Disk") {
            if let Some(v) = mib_rates(line).first() {
                self.write_speed = *v;
            }
            return true;
        }
        false
    }

    /// Enough of a reading to paint a real bar and numbers instead of a spinner.
    pub fn known(&self) -> bool {
        self.percent > 0.0 || self.downloaded > 0
    }
}

fn after<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    s.find(pat).map(|i| &s[i + pat.len()..])
}

/// Every `<n> MiB/s` value on a line, in bytes per second.
fn mib_rates(line: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i) = rest.find(" MiB/s") {
        let num: String = rest[..i]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if let Ok(v) = num.parse::<f64>() {
            out.push(v * 1024.0 * 1024.0);
        }
        rest = &rest[i + " MiB/s".len()..];
    }
    out
}

fn hms_secs(s: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut parts = 0;
    for (i, part) in s.trim().split(':').rev().enumerate() {
        if i > 2 {
            return None;
        }
        total += part.trim().parse::<u64>().ok()? * 60u64.pow(i as u32);
        parts += 1;
    }
    (parts >= 2).then_some(total)
}

/// Where downloads go: the chosen folder, else `~/Games/Epic`.
pub fn install_dir(configured: &str) -> PathBuf {
    let t = configured.trim();
    if t.is_empty() {
        crate::paths::home().join("Games").join("Epic")
    } else {
        PathBuf::from(t)
    }
}

/// Parses `legendary list-games --json`: a JSON array of objects, each with at
/// least `app_name` and usually `title`. Nested objects (metadata) are skipped.
pub fn parse_games_json(text: &str, installed: &[String]) -> Vec<EpicGame> {
    let mut games: Vec<EpicGame> = Vec::new();
    let mut depth = 0i32;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut esc = false;
    for (i, b) in text.bytes().enumerate() {
        if in_str {
            match b {
                _ if esc => esc = false,
                b'\\' => esc = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(s) = start.take() {
                        if let Some(obj) = text.get(s..=i) {
                            if let Some(app_name) = field_str(obj, "app_name") {
                                // Skip DLC/extra entitlements: `legendary` lists them too, but they
                                // cannot be installed as games.
                                if is_extra(obj) {
                                    continue;
                                }
                                // Not `title`: the first `"title"` inside an entry lives in
                                // metadata.dlcItemList, so a game would be labelled with one of its
                                // DLCs ("Brotato: Abyssal Terrors"). The real name is `app_title`.
                                let title = field_str(obj, "app_title")
                                    .or_else(|| field_str(obj, "title"))
                                    .map(|t| t.trim().to_string())
                                    .filter(|t| !t.is_empty())
                                    .unwrap_or_else(|| app_name.clone());
                                let (namespace, catalog_id, linux) = asset_facts(obj);
                                games.push(EpicGame {
                                    namespace,
                                    catalog_id,
                                    linux,
                                    installed: installed.iter().any(|a| a == &app_name),
                                    developer: metadata_str(obj, "developer")
                                        .map(|d| d.trim().to_string())
                                        .unwrap_or_default(),
                                    folder: custom_attr(obj, "FolderName")
                                        .map(|f| f.trim().to_string())
                                        .filter(|f| !f.is_empty())
                                        .unwrap_or_else(|| app_name.clone()),
                                    app_name,
                                    title,
                                    native: false,
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // Dedupe by app_name keeping the first listing (which carries its own title), then sort by
    // title. `dedup_by` only collapses neighbours, so de-dupe before sorting.
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert(g.app_name.clone()));
    games.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    games
}

/// A string from the entry's `metadata` block only. The nested `dlcItemList` also carries
/// `developer`/`description` keys, so scanning the whole entry would pick a DLC's studio.
/// Namespace, catalog item and whether a Linux build exists, read out of the entry's
/// `asset_infos` map (its keys are the platforms Epic ships for).
fn asset_facts(obj: &str) -> (String, String, bool) {
    let mut namespace = String::new();
    let mut catalog = String::new();
    let mut linux = false;
    let Ok(value) = serde_json::from_str::<serde_json::Value>(obj) else {
        return (namespace, catalog, linux);
    };
    let Some(map) = value.get("asset_infos").and_then(|a| a.as_object()) else {
        return (namespace, catalog, linux);
    };
    for (platform, asset) in map {
        if platform.eq_ignore_ascii_case("linux") {
            linux = true;
        }
        let pick = |key: &str| asset.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if namespace.is_empty() {
            namespace = pick("namespace");
        }
        if catalog.is_empty() {
            catalog = pick("catalog_item_id");
        }
    }
    (namespace, catalog, linux)
}

fn metadata_str(obj: &str, key: &str) -> Option<String> {
    let start = obj.find("\"metadata\"")?;
    let rest = &obj[start..];
    let end = rest.find("\"dlcItemList\"").unwrap_or(rest.len());
    field_str(rest.get(..end)?, key)
}

/// A `customAttributes` value, e.g. `"FolderName": {"type": "STRING", "value": "Brotato"}`.
fn custom_attr(obj: &str, key: &str) -> Option<String> {
    let start = obj.find(&format!("\"{key}\""))?;
    let tail = &obj[start..];
    let v = tail.find("\"value\"")?;
    field_str(&tail[v..], "value")
}

/// True for DLC and add-on entitlements, which `legendary` also lists. They carry a
/// `digitalextras`/`addons` category and cannot be installed as games.
fn is_extra(obj: &str) -> bool {
    let Some(at) = obj.find("\"categories\"") else {
        return false;
    };
    let window: String = obj.get(at..).unwrap_or_default().chars().take(600).collect();
    window.contains("\"digitalextras\"") || window.contains("\"addons\"")
}

/// The value of a top-level `"key": 12345` pair in a flat object.
fn field_u64(obj: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let at = obj.find(&needle)? + needle.len();
    let rest = obj.get(at..)?.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The value of a top-level `"key": "text"` pair in a flat object.
fn field_str(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = obj.find(&needle)? + needle.len();
    let rest = obj.get(at..)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let chars: Vec<char> = rest.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '"' => return Some(out),
            '\\' => {
                i += 1;
                match chars.get(i).copied() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('u') => {
                        // `\u00ae` and friends: read four hex digits and keep the character.
                        let hex: String = chars.iter().skip(i + 1).take(4).collect();
                        if let Ok(v) = u32::from_str_radix(&hex, 16) {
                            if let Some(c) = char::from_u32(v) {
                                out.push(c);
                            }
                        }
                        i += 4;
                    }
                    Some(c) => out.push(c),
                    None => return Some(out),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    None
}

fn all_field_strs(text: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = text[from..].find(&needle) {
        let at = from + pos;
        let obj = &text[at..];
        match field_str(obj, key) {
            Some(v) => {
                out.push(v);
                from = at + needle.len();
            }
            None => from = at + needle.len(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_login_means_one_menu_row() {
        // A re-login of the same account used to land in a second file under an
        // older naming rule; the menu must collapse them by id, newest first.
        let dupes = vec![
            ("playerone-8ef2".into(), "PlayerOne".into(), "id889".into(), 100),
            ("playerone".into(), "PlayerOne".into(), "id889".into(), 200),
            ("playertwo-9040".into(), "PlayerTwo".into(), "id7af".into(), 50),
        ];
        let out = dedupe_accounts(dupes);
        assert_eq!(out.len(), 2, "same id collapses to one row");
        assert_eq!(out[0].0, "playerone", "the newest file keeps the slug");
        assert_eq!(out[0].1, "PlayerOne");
        assert_eq!(out[1].0, "playertwo-9040");
        // Files without an id cannot be collapsed; they stay one row each.
        let blind = vec![
            ("a".into(), "A".into(), String::new(), 1),
            ("b".into(), "B".into(), String::new(), 2),
        ];
        assert_eq!(dedupe_accounts(blind).len(), 2);
    }

    #[test]
    fn reads_sizes_out_of_legendary_info_json() {
        // Shape taken from a real `legendary info ArcadeParadise --json`.
        let text = r#"{"game": {"title": "Arcade Paradise", "version": "1178"},
            "manifest": {"size": 293808, "launch_exe": "ArcadeParadise.exe",
                         "disk_size": 4564335250, "download_size": 2679101356}}"#;
        let info = parse_game_info(text).unwrap();
        assert_eq!(info.download, 2_679_101_356);
        assert_eq!(info.disk, 4_564_335_250);
        assert_eq!(info.version, "1178");
        assert_eq!(info.external, None, "a normal game installs through legendary");
        // Shape from a real `legendary info verdi --json` (Dragon Age: Inquisition).
        let ea = r#"{"game": {"version": "v01.00", "external_activation": "The EA App"},
            "manifest": {"disk_size": 1, "download_size": 1}}"#;
        assert_eq!(
            parse_game_info(ea).unwrap().external.as_deref(),
            Some("The EA App")
        );
        assert!(parse_game_info("{}").is_err(), "no manifest means no answer");
        assert!(parse_game_info("not json").is_err());
    }

    const SAMPLE: &str = r#"[
      {"app_name": "Sugar", "title": "Rocket League®", "metadata": {"developer": "Psyonix"},
       "namespace": "abc", "product_id": "p1"},
      {"app_name": "Fortnite", "metadata": {}, "namespace": "def"},
      {"app_name": "Sugar", "title": "Duplicate", "metadata": {}}
    ]"#;

    #[test]
    fn parses_list_games_json() {
        let g = parse_games_json(SAMPLE, &["Sugar".to_string()]);
        assert_eq!(g.len(), 2, "duplicates collapse: {g:?}");
        let rl = g.iter().find(|x| x.app_name == "Sugar").unwrap();
        assert_eq!(rl.title, "Rocket League®");
        assert!(rl.installed);
        let fortnite = g.iter().find(|x| x.app_name == "Fortnite").unwrap();
        assert_eq!(fortnite.title, "Fortnite", "title falls back to app_name");
        assert!(!fortnite.installed);
    }

    #[test]
    fn check_updates_reads_the_latest_version_per_app() {
        let text = "\
Available games:
 * Brotato (App name: Boga | Version: v1.2.0.4 | Platform: Windows | 324.00 MiB)
  -> Update available! Installed: v1.2.0.4, Latest: v1.2.0.5-7861ae5-win
 * Rocket League® (App name: Sugar | Version: ++Prime+Update60-CL-528869 | Platform: Windows | 40.67 GiB)
  -> Update available! Installed: ++Prime+Update60-CL-528869, Latest: ++Prime+Update60.1-CL-533021
 * Fall Guys (App name: Fnamornix | Version: 1.0 | Platform: Windows | 20.00 GiB)
";
        assert_eq!(
            parse_check_updates(text, "Sugar").as_deref(),
            Some("++Prime+Update60.1-CL-533021")
        );
        assert_eq!(
            parse_check_updates(text, "Boga").as_deref(),
            Some("v1.2.0.5-7861ae5-win")
        );
        // No "Update available!" line follows Fall Guys → it is current.
        assert_eq!(parse_check_updates(text, "Fnamornix"), None);
        // A prefix must not match a different app name.
        assert_eq!(parse_check_updates(text, "Sug"), None);
    }

    #[test]
    fn move_command_moves_the_folder_then_rewrites_legendary() {
        let c = move_cmd(
            Path::new("/tmp/legendary"),
            "Sugar",
            Path::new("/home/me/Games/Epic/RocketLeague"),
            Path::new("/mnt/games/epic"),
        );
        assert_eq!(c.get_program().to_string_lossy(), "bash");
        let args: Vec<String> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // bash -c <script> bash <src> <base> <legendary> <app>
        assert_eq!(args[0], "-c");
        let script = &args[1];
        assert!(script.contains("mv --"), "does the real cross-drive move");
        assert!(
            script.contains("move \"$app\" \"$base\" --skip-move"),
            "then only rewrites legendary's records"
        );
        assert_eq!(args[2], "bash"); // $0
        assert_eq!(args[3], "/home/me/Games/Epic/RocketLeague"); // $1 src
        assert_eq!(args[4], "/mnt/games/epic"); // $2 base
        assert_eq!(args[5], "/tmp/legendary"); // $3 legendary
        assert_eq!(args[6], "Sugar"); // $4 app
    }

    #[test]
    fn install_path_defaults_and_overrides() {
        assert!(install_dir("").ends_with("Games/Epic"));
        assert_eq!(install_dir("/mnt/games/epic").display().to_string(), "/mnt/games/epic");
    }

    #[test]
    fn install_cmd_is_quiet_and_skips_extras() {
        let c = install_cmd(
            Path::new("/bin/legendary"),
            "Sugar",
            Path::new("/mnt/games/epic"),
            "Windows",
        );
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[0], "install");
        assert_eq!(args[1], "Sugar");
        assert!(args.windows(2).any(|w| w == ["--base-path", "/mnt/games/epic"]));
        for flag in ["--yes", "--skip-dlcs", "--disable-sdl", "--disable-cloud"] {
            assert!(args.iter().any(|a| a == flag), "missing {flag}");
        }
        // The build to fetch is explicit, so a Linux port is never forced on someone.
        assert!(args.windows(2).any(|w| w == ["--platform", "Windows"]));

        let c = install_cmd(Path::new("/bin/legendary"), "Sugar", Path::new("/tmp"), "linux");
        let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|w| w == ["--platform", "Linux"]));
    }

    #[test]
    fn parses_installed_games_with_size_and_exe() {
        let text = r#"[
  {
    "app_name": "Sugar",
    "install_path": "/mnt/games/games/rocketleague",
    "title": "Rocket League\u00ae",
    "version": "++Prime+Update60",
    "executable": "Binaries/Win64/Launcher.exe",
    "install_size": 43667660596,
    "platform": "Windows"
  },
  {"app_name": "Bare"}
]"#;
        let g = parse_installed_json(text);
        assert_eq!(g.len(), 2);
        // Sorted by title, so the entry with no title sorts under its app name.
        assert_eq!(g[0].app_name, "Bare");
        assert_eq!(g[1].title, "Rocket League®");
        assert_eq!(g[1].size, 43_667_660_596);
        assert_eq!(g[1].platform, "Windows");
        assert_eq!(
            g[1].exe.as_ref().unwrap().to_string_lossy(),
            "/mnt/games/games/rocketleague/Binaries/Win64/Launcher.exe"
        );
    }

    #[test]
    fn adopt_install_handles_both_record_shapes() {
        // legendary and Heroic both write a map keyed by app name, not a list.
        let missing = format!("LauncherNoCopy{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("launcher-epic-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("legendary")).unwrap();
        let real = dir.join("moved-here");
        std::fs::create_dir_all(&real).unwrap();
        let file = dir.join("legendary/installed.json");
        std::fs::write(
            &file,
            format!(
                r#"{{"{missing}": {{"app_name": "{missing}", "install_path": "{}/gone"}}}}"#,
                dir.display()
            ),
        )
        .unwrap();

        let doc = serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(&file).unwrap(),
        )
        .unwrap();
        assert_eq!(records(&doc).len(), 1);

        let previous = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        // The recorded folder is gone and no copy exists anywhere, so the repair says so
        // instead of pretending the update can run.
        assert_eq!(
            adopt_install(&missing).unwrap_err(),
            "its folder is gone and no other copy was found"
        );
        assert_eq!(
            adopt_install("NotRecordedAnywhere").unwrap_err(),
            "legendary has no install record for it"
        );
        // A record that already points at a real folder needs no repair.
        std::fs::write(
            &file,
            format!(
                r#"{{"{missing}": {{"app_name": "{missing}", "install_path": "{}"}}}}"#,
                real.display()
            ),
        )
        .unwrap();
        assert_eq!(adopt_install(&missing).unwrap(), real);
        // And the rewrite the repair performs lands in the record itself.
        let mut doc: serde_json::Value = serde_json::from_str(
            &format!(
                r#"{{"{missing}": {{"app_name": "{missing}", "install_path": "/gone"}}}}"#
            ),
        )
        .unwrap();
        record_mut(&mut doc, &missing).unwrap()["install_path"] =
            serde_json::Value::String(real.display().to_string());
        assert!(doc.to_string().contains("moved-here"));
        match previous {
            Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_legendary_progress_lines() {
        let mut p = Progress::default();
        assert!(!p.feed("[cli] INFO: installing Sugar"));
        assert!(!p.known());

        assert!(p.feed(
            "[DLManager] INFO: = Progress: 4.21% (142/3372), Running for 00:00:09, ETA: 00:03:11"
        ));
        assert_eq!(p.percent, 4.21);
        assert_eq!(p.eta_secs, Some(191));
        assert!(p.known());

        assert!(p.feed("[DLManager] INFO:  - Downloaded: 122.50 MiB, Written: 260.10 MiB"));
        assert_eq!(p.downloaded, 128_450_560);

        // Raw / decompressed speeds: the decompressed figure is the one Heroic reports.
        assert!(p.feed(
            "[DLManager] INFO:  + Download\t- 24.51 MiB/s (raw) / 26.02 MiB/s (decompressed)"
        ));
        assert!((p.down_speed - 26.02 * 1024.0 * 1024.0).abs() < 1.0);

        assert!(p.feed("[DLManager] INFO:  + Disk\t- 61.30 MiB/s (write) / 0.00 MiB/s (read)"));
        assert!((p.write_speed - 61.30 * 1024.0 * 1024.0).abs() < 1.0);
    }

    #[test]
    fn verify_pass_is_named_then_cleared_by_real_progress() {
        // legendary hashes an adopted install before patching it and prints no percentages
        // during that pass, which is what made an update look stuck.
        let mut p = Progress::default();
        assert!(p.feed(
            "[Core] INFO: Verifying \"Rocket League®\" version \"++Prime+Update60-CL-528869-pchotfix4\""
        ));
        assert!(p.verifying);
        assert!(!p.known());

        assert!(p.feed(
            "[DLManager] INFO: = Progress: 12.00% (405/3372), Running for 00:01:09, ETA: 00:08:11"
        ));
        assert!(!p.verifying, "a real download pass means verification is over");
        assert!(p.known());
    }
    #[test]
    fn reads_platforms_and_catalog_ids_from_asset_infos() {
        let win_only = r#"{"app_name":"Sugar","title":"Rocket League",
            "asset_infos":{"Windows":{"app_name":"Sugar","namespace":"ns1","catalog_item_id":"cat1","label_name":"Live-Windows"}}}"#;
        let (ns, cat, linux) = asset_facts(win_only);
        assert_eq!(ns, "ns1");
        assert_eq!(cat, "cat1");
        assert!(!linux, "a Windows-only entry has no Linux port");

        let both = r#"{"app_name":"Sugar","title":"Rocket League",
            "asset_infos":{
                "Windows":{"app_name":"Sugar","namespace":"ns1","catalog_item_id":"cat1"},
                "Linux":{"app_name":"SugarLinux","namespace":"ns1","catalog_item_id":"cat1"}}}"#;
        let (_, _, linux) = asset_facts(both);
        assert!(linux, "a Linux key means a native build exists");

        let (ns, cat, linux) = asset_facts("{}");
        assert!(ns.is_empty() && cat.is_empty() && !linux);
    }

    #[test]
    fn strip_html_leaves_readable_prose() {
        let raw = "<p>Brotato is a <b>top-down</b> arena shooter.</p><br/>Sixteen characters.<ul><li>Wave 1</li><li>Wave 2</li></ul>Tom &amp; Jerry &quot;co&quot;&nbsp;op";
        let out = strip_html(raw);
        assert!(out.contains("Brotato is a top-down arena shooter."));
        assert!(out.contains("\n- Wave 1"), "list items keep their bullet: {out}");
        assert!(out.contains("Tom & Jerry \"co\" op"), "entities decode: {out}");
        assert!(!out.contains('<'), "no tags survive: {out}");
        assert!(!out.contains("&amp;"), "no entities survive: {out}");
    }

    #[test]
    fn slug_of_kebabs_like_the_store_urls() {
        assert_eq!(slug_of("Fall Guys"), "fall-guys");
        // The part before the punctuation is what the store page uses for old titles.
        assert_eq!(slug_of("Fallout 2: A Post Nuclear Role Playing Game"), "fallout-2-a-post-nuclear-role-playing-game");
        assert_eq!(slug_of("Rocket League\u{00ae}"), "rocket-league");
        assert_eq!(slug_of("fallout2"), "fallout2");
    }

    #[test]
    fn heroic_library_cache_maps_to_epic_games() {
        let raw = r#"{"__timestamp":{"library":"Thu Dec 03 2026"},"library":[
            {"app_name":"Sugar","title":"Rocket League","developer":"Psyonix LLC",
             "folder_name":"rocketleague","namespace":"ns1","is_linux_native":false},
            {"app_name":"Brotato","title":"Brotato","developer":"Blobfish",
             "folder_name":"","namespace":"ns2","is_linux_native":true}]}"#;
        let games = parse_heroic_library(raw, &["Brotato".to_string()]);
        assert_eq!(games.len(), 2);
        let rocket = &games[0];
        assert_eq!(rocket.app_name, "Sugar");
        assert_eq!(rocket.title, "Rocket League");
        assert_eq!(rocket.folder, "rocketleague");
        assert_eq!(rocket.namespace, "ns1");
        assert!(!rocket.installed, "not in the installed list");
        assert!(!rocket.native);
        let brotato = &games[1];
        assert!(brotato.installed, "cache entry flagged by legendary's installed.json");
        assert!(brotato.native, "Heroic's is_linux_native drives the penguin");
        assert_eq!(brotato.folder, "Brotato", "empty folder_name falls back to the app name");
        assert!(brotato.catalog_id.is_empty(), "the cache has no catalog ids");
        assert!(parse_heroic_library("not json", &[]).is_empty());
    }

    #[test]
    fn extract_code_takes_code_json_or_link() {
        let raw = "eyJhbGciOiJIUzI1NiJ9.test.signature";
        assert_eq!(super::extract_code(raw).unwrap(), raw);
        assert_eq!(
            super::extract_code(&format!("\"{raw}\"")).unwrap(),
            raw
        );
        assert_eq!(
            super::extract_code(&format!("{{\"authorizationCode\":\"{raw}\",\"expiresInSeconds\":7199}}"))
                .unwrap(),
            raw
        );
        assert_eq!(
            super::extract_code(&format!("https://www.epicgames.com/id/api/redirect?clientId=x&authorizationCode={raw}&sid=y"))
                .unwrap(),
            raw
        );
        assert!(super::extract_code("").is_err());
        assert!(super::extract_code("not a code at all, this sentence has spaces").is_err());
    }

}
