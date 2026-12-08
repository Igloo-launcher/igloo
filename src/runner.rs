//! Running Windows games on Linux via Proton (umu-run or direct), Wine, or native Linux.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunnerKind {
    Proton,
    Wine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runner {
    pub id: String,
    pub name: String,
    pub kind: RunnerKind,
    pub path: PathBuf,
}

impl Runner {
    pub fn wineserver(&self) -> Option<PathBuf> {
        match self.kind {
            RunnerKind::Proton => ["files/bin/wineserver", "dist/bin/wineserver"]
                .iter()
                .map(|p| self.path.join(p))
                .find(|p| p.is_file()),
            RunnerKind::Wine => {
                let s = self.path.with_file_name("wineserver");
                s.is_file().then_some(s)
            }
        }
    }
}

fn steam_roots() -> Vec<PathBuf> {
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

fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for line in text.lines() {
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 4 && parts[1] == "path" {
                out.push(PathBuf::from(parts[3].replace("\\\\", "\\")));
            }
        }
    }
    out
}

pub fn discover() -> Vec<Runner> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut compat = vec![
        PathBuf::from("/usr/share/steam/compatibilitytools.d"),
        PathBuf::from("/usr/local/share/steam/compatibilitytools.d"),
    ];
    for root in steam_roots() {
        compat.push(root.join("compatibilitytools.d"));
        for lib in libraries(&root) {
            if let Ok(rd) = std::fs::read_dir(lib.join("steamapps/common")) {
                dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("Proton"))
                }));
            }
        }
    }
    for c in compat {
        if let Ok(rd) = std::fs::read_dir(c) {
            dirs.extend(rd.flatten().map(|e| e.path()));
        }
    }
    let home = crate::paths::home();
    for heroic_tools in [
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/tools/proton"),
        home.join(".config/heroic/tools/proton"),
    ] {
        if let Ok(rd) = std::fs::read_dir(heroic_tools) {
            dirs.extend(rd.flatten().map(|e| e.path()));
        }
    }
    let mut runners: Vec<Runner> = Vec::new();
    let mut wine_builds: Vec<Runner> = Vec::new();
    for d in dirs {
        if !d.join("proton").is_file() {
            // A plain Wine build (Wine-GE from the downloader) has bin/wine and no proton script.
            let wine = d.join("bin/wine");
            if is_executable(&wine) {
                let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if !wine_builds.iter().any(|r| r.path == wine) {
                    wine_builds.push(Runner {
                        id: wine.display().to_string(),
                        name,
                        kind: RunnerKind::Wine,
                        path: wine,
                    });
                }
            }
            continue;
        }
        let real = d.canonicalize().unwrap_or_else(|_| d.clone());
        if runners
            .iter()
            .any(|r| r.path.canonicalize().unwrap_or_else(|_| r.path.clone()) == real)
        {
            continue;
        }
        let name = d
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        runners.push(Runner {
            id: d.display().to_string(),
            name,
            kind: RunnerKind::Proton,
            path: d,
        });
    }
    runners.sort_by(|a, b| proton_rank(&b.name).cmp(&proton_rank(&a.name)));
    runners.extend(wine_builds);
    if let Some(wine) = which("wine").or_else(|| which("wine64")) {
        runners.push(Runner {
            id: wine.display().to_string(),
            name: "System Wine".into(),
            kind: RunnerKind::Wine,
            path: wine,
        });
    }
    runners
}

fn proton_rank(name: &str) -> (u8, Vec<u32>) {
    let l = name.to_ascii_lowercase();
    let family = if l.contains("experimental") {
        3
    } else if l.contains("ge-proton") {
        2
    } else if l.contains("cachyos") {
        1
    } else {
        0
    };
    let nums = name
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok())
        .collect();
    (family, nums)
}

pub fn which(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(cmd))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn umu_run() -> Option<PathBuf> {
    which("umu-run").or_else(|| {
        let home = crate::paths::home();
        [
            ".local/share/faugus-launcher/umu-run",
            ".local/bin/umu-run",
            ".local/share/umu/umu-run",
        ]
        .iter()
        .map(|p| home.join(p))
        .find(|p| is_executable(p))
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Method {
    #[default]
    Auto,
    Umu,
    Direct,
}

impl Method {
    pub const ALL: [Method; 3] = [Method::Auto, Method::Umu, Method::Direct];
    pub fn label(self) -> &'static str {
        match self {
            Method::Auto => "Automatic (umu-run when installed)",
            Method::Umu => "umu-run (Steam Linux Runtime)",
            Method::Direct => "Proton directly",
        }
    }
}

pub struct Launch<'a> {
    pub runner: &'a Runner,
    pub method: Method,
    pub prefix: &'a Path,
    pub exe: &'a Path,
    pub args: &'a [String],
    pub game_id: &'a str,
    /// The store umu should treat the game as ("egs" for Epic, "none" otherwise);
    /// it decides which per-game fixes and online handling umu applies.
    pub store: &'a str,
}

pub fn command(l: &Launch) -> Result<(Command, String), String> {
    std::fs::create_dir_all(l.prefix)
        .map_err(|e| format!("Could not make the Wine prefix {}: {e}", l.prefix.display()))?;
    match l.runner.kind {
        RunnerKind::Wine => {
            let mut c = Command::new(&l.runner.path);
            c.arg(l.exe).args(l.args).env("WINEPREFIX", l.prefix);
            Ok((c, format!("Wine at {}", l.runner.path.display())))
        }
        RunnerKind::Proton => {
            let umu = match l.method {
                Method::Direct => None,
                Method::Umu => Some(umu_run().ok_or(
                    "umu-run was not found. Install umu-launcher, or choose Proton directly in Settings.",
                )?),
                Method::Auto => umu_run(),
            };
            if let Some(umu) = umu {
                let mut c = Command::new(&umu);
                c.arg(l.exe)
                    .args(l.args)
                    .env("WINEPREFIX", l.prefix)
                    .env("PROTONPATH", &l.runner.path)
                    .env("GAMEID", l.game_id)
                    .env("STORE", l.store);
                Ok((c, format!("{} through umu-run", l.runner.name)))
            } else {
                let pfx = l.prefix.join("pfx");
                if std::fs::symlink_metadata(&pfx).is_err() {
                    let _ = std::os::unix::fs::symlink(".", &pfx);
                }
                let client = steam_roots()
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| crate::paths::home().join(".steam/root"));
                let mut c = Command::new(l.runner.path.join("proton"));
                c.arg("run")
                    .arg(l.exe)
                    .args(l.args)
                    .env("STEAM_COMPAT_DATA_PATH", l.prefix)
                    .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", client)
                    .env("WINEPREFIX", &pfx)
                    .env("SteamGameId", l.game_id)
                    .env("SteamAppId", "0");
                Ok((c, format!("{} (Proton directly)", l.runner.name)))
            }
        }
    }
}

pub fn kill_prefix(runner: &Runner, prefix: &Path) {
    if let Some(ws) = runner.wineserver() {
        let _ = Command::new(ws)
            .arg("-k")
            .env("WINEPREFIX", prefix)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proton_ranking_prefers_experimental_and_ge() {
        let mut names = vec!["Proton 9.0", "GE-Proton10-3", "Proton - Experimental", "GE-Proton11-7"];
        names.sort_by(|a, b| proton_rank(b).cmp(&proton_rank(a)));
        assert_eq!(names[0], "Proton - Experimental");
        assert_eq!(names[1], "GE-Proton11-7");
    }
}
