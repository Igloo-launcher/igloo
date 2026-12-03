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
            let placed = std::fs::read_to_string(&marker_path).unwrap_or_default();
            let dll_name = placed.trim();
            if !dll_name.is_empty() {
                let target = game_dir.join(dll_name);
                let _ = std::fs::remove_file(&target);
                let backup = game_dir.join(format!("{dll_name}.launcher-orig"));
                if backup.is_file() {
                    let _ = std::fs::rename(&backup, &target);
                }
            }
            let _ = std::fs::remove_file(&marker_path);
            return Ok(Some("Removed OptiScaler proxy DLL".into()));
        }
        return Ok(None);
    }

    let Some(src) = source_dll else {
        return Err("OptiScaler.dll was not found. Set its path in Settings > Runner & Tools.".into());
    };
    let target_name = proxy.filename();
    // If previously deployed under a different proxy name, clean that up first.
    if marker_path.is_file() {
        let prev = std::fs::read_to_string(&marker_path).unwrap_or_default();
        let prev = prev.trim();
        if !prev.is_empty() && prev != target_name {
            sync(game_dir, false, proxy, None)?;
        }
    }

    let target = game_dir.join(target_name);
    let backup = game_dir.join(format!("{target_name}.launcher-orig"));
    if !marker_path.is_file() && target.is_file() && !backup.exists() {
        std::fs::rename(&target, &backup)
            .map_err(|e| format!("Could not back up existing {target_name}: {e}"))?;
    }
    std::fs::copy(src, &target)
        .map_err(|e| format!("Could not copy OptiScaler to {}: {e}", target.display()))?;
    std::fs::write(&marker_path, target_name.as_bytes())
        .map_err(|e| format!("Could not write OptiScaler marker: {e}"))?;
    Ok(Some(format!("OptiScaler active as {target_name}")))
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
}
