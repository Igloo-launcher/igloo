//! OptiScaler deployment & clean removal per game directory.
//!
//! OptiScaler works as a DXGI/version/winmm proxy DLL alongside the game `.exe`, plus an
//! optional `OptiScaler.ini`. We keep a tiny `.launcher-optiscaler` marker so we only remove
//! files we placed, and back up/restore any original DLL if one existed.

use std::path::{Path, PathBuf};

const MARKER: &str = ".launcher-optiscaler";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProxyDll {
    #[default]
    Dxgi,
    Version,
    Winmm,
    Dbghelp,
}

impl ProxyDll {
    pub const ALL: [ProxyDll; 4] = [
        ProxyDll::Dxgi,
        ProxyDll::Version,
        ProxyDll::Winmm,
        ProxyDll::Dbghelp,
    ];

    pub fn filename(self) -> &'static str {
        match self {
            ProxyDll::Dxgi => "dxgi.dll",
            ProxyDll::Version => "version.dll",
            ProxyDll::Winmm => "winmm.dll",
            ProxyDll::Dbghelp => "dbghelp.dll",
        }
    }
}

/// Finds `OptiScaler.dll` (or `dxgi.dll`) inside a configured path (file or folder), or in
/// common user locations (`~/.local/share/optiscaler`, `~/OptiScaler`).
pub fn find_source(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let p = PathBuf::from(configured.trim());
        if p.is_file() {
            return Some(p);
        }
        if p.is_dir() {
            for name in ["OptiScaler.dll", "dxgi.dll"] {
                let c = p.join(name);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }
    let home = crate::paths::home();
    for dir in [
        crate::paths::data_root().join("optiscaler"),
        home.join(".local/share/optiscaler"),
        home.join("OptiScaler"),
    ] {
        for name in ["OptiScaler.dll", "dxgi.dll"] {
            let c = dir.join(name);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// Folders of an OptiScaler release that belong beside the game too (the D3D12 Agility
/// runtime, DLSS presets, licences).
const RELEASE_DIRS: [&str; 3] = ["D3D12_Optiscaler", "DlssOverrides", "Licenses"];

/// Logs OptiScaler and its helpers write next to the game while it runs.
const RUNTIME_LOGS: [&str; 3] = ["OptiScaler.log", "fakenvapi.log", "dlssg_to_fsr3.log"];

/// Every file to place beside the game: `(source, name in the game folder)`. A full
/// release folder (recognised by its `OptiScaler.ini`) brings its upscaler and
/// frame-generation backends (`amd_fidelityfx_*`, `libxess*`, `fakenvapi`, ...): without
/// them OptiScaler loads but FSR 3.1, XeSS and frame generation have nothing to call.
/// A lone DLL somewhere else (say `~/Downloads`) is copied alone, never its neighbours.
fn release_files(src_dll: &Path, proxy: &str) -> Vec<(PathBuf, String)> {
    let mut out = vec![(src_dll.to_path_buf(), proxy.to_string())];
    let Some(dir) = src_dll.parent() else {
        return out;
    };
    if !dir.join("OptiScaler.ini").is_file() {
        return out;
    }
    let main = src_dll.file_name().map(|n| n.to_string_lossy().to_string());
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                let l = n.to_ascii_lowercase();
                (l.ends_with(".dll") || l.ends_with(".ini")) && Some(n) != main.as_ref()
            })
            .collect();
        names.sort();
        out.extend(names.into_iter().map(|n| (dir.join(&n), n)));
    }
    for sub in RELEASE_DIRS {
        collect_dir(&dir.join(sub), sub, &mut out);
    }
    out
}

fn collect_dir(dir: &Path, rel: &str, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = format!("{rel}/{}", e.file_name().to_string_lossy());
        let path = e.path();
        if path.is_dir() {
            collect_dir(&path, &name, out);
        } else if path.is_file() {
            out.push((path, name));
        }
    }
}

fn read_marker(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.contains(".."))
        .collect()
}

fn backup_of(game_dir: &Path, rel: &str) -> PathBuf {
    game_dir.join(format!("{rel}.launcher-orig"))
}

/// Takes out every file the marker lists, puts back the game's own copies, and drops
/// the folders that end up empty.
fn remove(game_dir: &Path, marker_path: &Path) {
    let placed = read_marker(marker_path);
    for rel in &placed {
        let target = game_dir.join(rel);
        let _ = std::fs::remove_file(&target);
        let backup = backup_of(game_dir, rel);
        if backup.is_file() {
            let _ = std::fs::rename(&backup, &target);
        }
    }
    for log in RUNTIME_LOGS {
        let _ = std::fs::remove_file(game_dir.join(log));
    }
    // Deepest first, so nested folders empty out before their parents.
    let mut dirs: Vec<&str> = placed
        .iter()
        .flat_map(|rel| {
            rel.match_indices('/').map(move |(i, _)| &rel[..i])
        })
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    dirs.dedup();
    for d in dirs {
        let _ = std::fs::remove_dir(game_dir.join(d));
    }
    let _ = std::fs::remove_file(marker_path);
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && std::fs::read(a).ok() == std::fs::read(b).ok(),
        _ => false,
    }
}

/// Where OptiScaler has to sit: beside the exe that renders. Unreal games often start
/// from a stub at the top (`Game.exe` next to `Engine/`) while the real program lives in
/// `<Project>/Binaries/Win64`, and a proxy next to the stub is never loaded.
pub fn deploy_dir(exe: &Path) -> PathBuf {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    if !dir.join("Engine").is_dir() {
        return dir;
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return dir;
    };
    for e in rd.flatten() {
        if e.file_name() == "Engine" {
            continue;
        }
        let win64 = e.path().join("Binaries/Win64");
        let has_exe = std::fs::read_dir(&win64).map_or(false, |r| {
            r.flatten().any(|f| f.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".exe"))
        });
        if has_exe {
            return win64;
        }
    }
    dir
}

/// Ensures OptiScaler is installed in `game_dir` as `proxy`, or cleanly removed if `enable` is false.
pub fn sync(
    game_dir: &Path,
    enable: bool,
    proxy: ProxyDll,
    source_dll: Option<&Path>,
) -> Result<Option<String>, String> {
    let marker_path = game_dir.join(MARKER);
    if !enable {
        if marker_path.is_file() {
            remove(game_dir, &marker_path);
            return Ok(Some("Removed OptiScaler from the game folder".into()));
        }
        return Ok(None);
    }

    let Some(src) = source_dll else {
        return Err("OptiScaler.dll was not found. Set its path in Settings > Runner & Tools.".into());
    };
    let target_name = proxy.filename();
    // The marker's first line is the proxy name. Deployed under another one: start over.
    let placed = read_marker(&marker_path);
    if placed.first().is_some_and(|p| p != target_name) {
        remove(game_dir, &marker_path);
    }
    let placed = read_marker(&marker_path);

    let files = release_files(src, target_name);
    let mut record: Vec<String> = Vec::with_capacity(files.len());
    let mut copied = 0usize;
    for (from, rel) in &files {
        let target = game_dir.join(rel);
        let ours = placed.contains(rel);
        record.push(rel.clone());
        if ours && target.is_file() {
            // The overlay saves its settings into OptiScaler.ini; keep them.
            if rel.eq_ignore_ascii_case("OptiScaler.ini") || same_file(from, &target) {
                continue;
            }
        }
        if !ours && target.is_file() {
            let backup = backup_of(game_dir, rel);
            if !backup.exists() {
                std::fs::rename(&target, &backup)
                    .map_err(|e| format!("Could not back up the game's own {rel}: {e}"))?;
            }
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
        }
        std::fs::copy(from, &target)
            .map_err(|e| format!("Could not copy {rel} into {}: {e}", game_dir.display()))?;
        copied += 1;
        // Written after every file so a failed copy still leaves a marker that undoes it.
        std::fs::write(&marker_path, record.join("\n"))
            .map_err(|e| format!("Could not write OptiScaler marker: {e}"))?;
    }
    std::fs::write(&marker_path, record.join("\n"))
        .map_err(|e| format!("Could not write OptiScaler marker: {e}"))?;
    let what = if files.len() == 1 {
        "only the DLL: its release folder was not found, so FSR, XeSS and frame generation backends are missing".to_string()
    } else {
        format!("{} files", files.len())
    };
    Ok(Some(if copied == 0 {
        format!("OptiScaler active as {target_name} (already in place, {what})")
    } else {
        format!("OptiScaler active as {target_name} ({what})")
    }))
}

/// The newest OptiScaler release into `dest` (`data_root/optiscaler`), unpacked with
/// 7-Zip since it ships as a `.7z`. Returns the release tag.
pub fn download_latest(dest: &Path) -> Result<String, String> {
    let seven = crate::deps::seven_zip().ok_or("7-Zip is not installed, and OptiScaler ships as a .7z archive.")?;
    let api = std::process::Command::new("curl")
        .args(["-sfL", "--max-time", "60", "https://api.github.com/repos/optiscaler/OptiScaler/releases/latest"])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !api.status.success() {
        return Err("GitHub did not answer. Try again later.".into());
    }
    let (tag, url) = parse_release(&String::from_utf8_lossy(&api.stdout))?;

    let work = dest.with_file_name("optiscaler.part");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not create {}: {e}", work.display()))?;
    let archive = work.join("optiscaler.7z");
    let got = std::process::Command::new("curl")
        .args(["-sfL", "--max-time", "900", "-o"])
        .arg(&archive)
        .arg(&url)
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if !got.success() {
        let _ = std::fs::remove_dir_all(&work);
        return Err(format!("The {tag} download failed."));
    }
    let out = work.join("files");
    let unpacked = std::process::Command::new(&seven)
        .arg("x")
        .arg("-y")
        .arg(format!("-o{}", out.display()))
        .arg(&archive)
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("7-Zip: {e}"))?;
    if !unpacked.success() || !out.join("OptiScaler.dll").is_file() {
        let _ = std::fs::remove_dir_all(&work);
        return Err(format!("The {tag} archive did not unpack to an OptiScaler release."));
    }
    let _ = std::fs::remove_dir_all(dest);
    std::fs::rename(&out, dest).map_err(|e| format!("Could not move OptiScaler into place: {e}"))?;
    let _ = std::fs::write(dest.join(".version"), &tag);
    let _ = std::fs::remove_dir_all(&work);
    Ok(tag)
}

/// The release tag and its `.7z` asset URL from GitHub's latest-release JSON.
fn parse_release(json: &str) -> Result<(String, String), String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub JSON: {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or("latest").to_string();
    let url = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["name"].as_str().is_some_and(|n| n.ends_with(".7z")))
        .find_map(|a| a["browser_download_url"].as_str())
        .ok_or_else(|| format!("Release {tag} has no .7z archive."))?;
    Ok((tag, url.to_string()))
}

/// The installed release tag, when Igloo downloaded it.
pub fn installed_version(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(".version")).ok().map(|s| s.trim().to_string())
}

/// Wine DLL override string for the selected proxy (`dxgi=n,b`, etc.).
pub fn dll_override(proxy: ProxyDll) -> String {
    let stem = proxy.filename().trim_end_matches(".dll");
    format!("{stem}=n,b")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_deploys_backs_up_original_and_restores_on_disable() {
        let dir = std::env::temp_dir().join(format!("launcher-opti-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("OptiScaler.dll");
        std::fs::write(&src, b"OPTISCALER").unwrap();
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("dxgi.dll"), b"ORIG_DXGI").unwrap();

        sync(&game, true, ProxyDll::Dxgi, Some(&src)).unwrap();
        assert_eq!(std::fs::read(game.join("dxgi.dll")).unwrap(), b"OPTISCALER");
        assert_eq!(std::fs::read(game.join("dxgi.dll.launcher-orig")).unwrap(), b"ORIG_DXGI");

        sync(&game, false, ProxyDll::Dxgi, None).unwrap();
        assert_eq!(std::fs::read(game.join("dxgi.dll")).unwrap(), b"ORIG_DXGI");
        assert!(!game.join(MARKER).exists());
        assert!(!game.join("dxgi.dll.launcher-orig").exists());

        std::fs::remove_dir_all(dir).unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("launcher-opti-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn full_release_is_deployed_and_removed_without_touching_game_files() {
        let dir = tmp("full");
        let rel = dir.join("release");
        std::fs::create_dir_all(rel.join("D3D12_Optiscaler")).unwrap();
        std::fs::create_dir_all(rel.join("Licenses")).unwrap();
        std::fs::write(rel.join("OptiScaler.dll"), b"OPTI").unwrap();
        std::fs::write(rel.join("OptiScaler.ini"), b"[Upscalers]").unwrap();
        std::fs::write(rel.join("amd_fidelityfx_dx12.dll"), b"FFX").unwrap();
        std::fs::write(rel.join("libxess.dll"), b"XESS_NEW").unwrap();
        std::fs::write(rel.join("setup_linux.sh"), b"#!").unwrap();
        std::fs::write(rel.join("D3D12_Optiscaler/D3D12Core.dll"), b"CORE").unwrap();
        std::fs::write(rel.join("Licenses/XeSS_LICENSE.txt"), b"L").unwrap();
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("libxess.dll"), b"XESS_GAME").unwrap();
        std::fs::write(game.join("game.exe"), b"EXE").unwrap();

        let msg = sync(&game, true, ProxyDll::Dxgi, Some(&rel.join("OptiScaler.dll"))).unwrap().unwrap();
        assert!(msg.contains("6 files"), "{msg}");
        assert_eq!(std::fs::read(game.join("dxgi.dll")).unwrap(), b"OPTI");
        assert_eq!(std::fs::read(game.join("amd_fidelityfx_dx12.dll")).unwrap(), b"FFX");
        assert_eq!(std::fs::read(game.join("D3D12_Optiscaler/D3D12Core.dll")).unwrap(), b"CORE");
        assert_eq!(std::fs::read(game.join("libxess.dll")).unwrap(), b"XESS_NEW");
        assert_eq!(std::fs::read(game.join("libxess.dll.launcher-orig")).unwrap(), b"XESS_GAME");
        assert!(!game.join("setup_linux.sh").exists());
        assert!(!game.join("OptiScaler.dll").exists());

        // Settings saved from the overlay survive the next launch.
        std::fs::write(game.join("OptiScaler.ini"), b"[Upscalers] Dx12Upscaler=xess").unwrap();
        let again = sync(&game, true, ProxyDll::Dxgi, Some(&rel.join("OptiScaler.dll"))).unwrap().unwrap();
        assert!(again.contains("already in place"), "{again}");
        assert_eq!(std::fs::read(game.join("OptiScaler.ini")).unwrap(), b"[Upscalers] Dx12Upscaler=xess");

        std::fs::write(game.join("OptiScaler.log"), b"log").unwrap();
        sync(&game, false, ProxyDll::Dxgi, None).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&game)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(left, ["game.exe", "libxess.dll"]);
        assert_eq!(std::fs::read(game.join("libxess.dll")).unwrap(), b"XESS_GAME");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "downloads the 70 MB release from GitHub"]
    fn download_latest_unpacks_a_real_release() {
        let dir = tmp("dl");
        let dest = dir.join("optiscaler");
        let tag = download_latest(&dest).unwrap();
        assert_eq!(installed_version(&dest).as_deref(), Some(tag.as_str()));
        assert!(dest.join("OptiScaler.ini").is_file());
        assert!(!dir.join("optiscaler.part").exists());
        let files = release_files(&dest.join("OptiScaler.dll"), "dxgi.dll");
        assert!(files.len() > 10, "{}", files.len());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_lone_dll_never_drags_its_neighbours_along() {
        let dir = tmp("lone");
        std::fs::write(dir.join("OptiScaler.dll"), b"OPTI").unwrap();
        std::fs::write(dir.join("something_else.dll"), b"X").unwrap();
        let files = release_files(&dir.join("OptiScaler.dll"), "winmm.dll");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].1, "winmm.dll");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreal_stub_deploys_next_to_the_real_binary() {
        let dir = tmp("ue");
        std::fs::create_dir_all(dir.join("Engine/Binaries/Win64")).unwrap();
        std::fs::create_dir_all(dir.join("MyGame/Binaries/Win64")).unwrap();
        std::fs::write(dir.join("MyGame.exe"), b"").unwrap();
        std::fs::write(dir.join("MyGame/Binaries/Win64/MyGame-Win64-Shipping.exe"), b"").unwrap();
        assert_eq!(deploy_dir(&dir.join("MyGame.exe")), dir.join("MyGame/Binaries/Win64"));
        let plain = tmp("plain");
        assert_eq!(deploy_dir(&plain.join("game.exe")), plain);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(plain).unwrap();
    }

    #[test]
    fn release_json_gives_the_7z_asset() {
        let j = r#"{"tag_name":"v0.9.5","assets":[{"name":"x.zip","browser_download_url":"u1"},{"name":"Optiscaler_0.9.5.7z","browser_download_url":"u2"}]}"#;
        assert_eq!(parse_release(j).unwrap(), ("v0.9.5".to_string(), "u2".to_string()));
        assert!(parse_release(r#"{"tag_name":"v1","assets":[]}"#).is_err());
    }
}
