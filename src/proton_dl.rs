//! Built-in Proton & Wine release manager (Proton-CachyOS, GE-Proton, Proton-EM, Wine-GE)
//! using system `curl` and `tar`, so no extra Rust crates.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    ProtonCachyOS,
    GeProton,
    ProtonEm,
    WineGe,
}

impl Source {
    pub const ALL: [Source; 4] = [
        Source::ProtonCachyOS,
        Source::GeProton,
        Source::ProtonEm,
        Source::WineGe,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Source::ProtonCachyOS => "Proton-CachyOS",
            Source::GeProton => "GE-Proton",
            Source::ProtonEm => "Proton-EM",
            Source::WineGe => "Wine-GE",
        }
    }

    pub fn repo(self) -> &'static str {
        match self {
            Source::ProtonCachyOS => "CachyOS/proton-cachyos",
            Source::GeProton => "GloriousEggroll/proton-ge-custom",
            // The project moved; the old repo name answers 404 from the API.
            Source::ProtonEm => "BananaWorks07/Proton",
            Source::WineGe => "GloriousEggroll/wine-ge-custom",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Source::ProtonCachyOS => "Optimized Proton by CachyOS (x86_64_v3, ntsync & Wayland patches).",
            Source::GeProton => "GloriousEggroll's Proton with extra media codecs and game fixes.",
            Source::ProtonEm => "Proton-EM with bleeding-edge Wine/ntsync/Wayland staging patches.",
            Source::WineGe => "GloriousEggroll's Wine build for non-Steam prefixes.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub source: Source,
    pub tag: String,
    pub asset_name: String,
    pub url: String,
    pub size: u64,
}

impl Release {
    /// Expected folder name prefix when extracted in `compatibilitytools.d`.
    pub fn folder_stem(&self) -> &str {
        self.asset_name
            .strip_suffix(".tar.xz")
            .or_else(|| self.asset_name.strip_suffix(".tar.gz"))
            .or_else(|| self.asset_name.strip_suffix(".tar.zst"))
            .unwrap_or(&self.tag)
    }
}

/// Primary `compatibilitytools.d` folder used by Steam / Proton / umu-run.
pub fn install_dir() -> PathBuf {
    let home = crate::paths::home();
    let candidates = [
        home.join(".steam/root"),
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
    ];
    for c in &candidates {
        if c.is_dir() {
            return c.join("compatibilitytools.d");
        }
    }
    home.join(".local/share/Steam/compatibilitytools.d")
}

pub fn available() -> bool {
    crate::runner::which("curl").is_some() && crate::runner::which("tar").is_some()
}

pub fn fetch_releases(source: Source) -> Result<Vec<Release>, String> {
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=10",
        source.repo()
    );
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "25",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "igloo/0.1",
            &url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run curl: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("GitHub API returned {}", out.status)
        } else {
            err
        });
    }
    let body = String::from_utf8_lossy(&out.stdout);
    parse_releases_json(source, &body)
}

pub fn parse_releases_json(source: Source, json_text: &str) -> Result<Vec<Release>, String> {
    let v: serde_json::Value =
        serde_json::from_str(json_text).map_err(|e| format!("Invalid GitHub JSON: {e}"))?;
    let Some(arr) = v.as_array() else {
        return Err("Unexpected response from GitHub releases API.".into());
    };
    let mut out = Vec::new();
    for rel in arr {
        // Nightlies are published as prereleases and would sit above every stable build.
        if rel["draft"].as_bool().unwrap_or(false) || rel["prerelease"].as_bool().unwrap_or(false) {
            continue;
        }
        let tag = rel["tag_name"].as_str().unwrap_or("").trim();
        if tag.is_empty() {
            continue;
        }
        let Some(assets) = rel["assets"].as_array() else {
            continue;
        };
        if let Some(asset) = pick_asset(source, assets) {
            let asset_name = asset["name"].as_str().unwrap_or("").to_string();
            let url = asset["browser_download_url"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let size = asset["size"].as_u64().unwrap_or(0);
            if !asset_name.is_empty() && !url.is_empty() {
                out.push(Release {
                    source,
                    tag: tag.to_string(),
                    asset_name,
                    url,
                    size,
                });
            }
        }
    }
    Ok(out)
}

fn pick_asset<'a>(
    source: Source,
    assets: &'a [serde_json::Value],
) -> Option<&'a serde_json::Value> {
    let candidates: Vec<&serde_json::Value> = assets
        .iter()
        .filter(|a| {
            let n = a["name"].as_str().unwrap_or("").to_ascii_lowercase();
            let is_archive =
                n.ends_with(".tar.xz") || n.ends_with(".tar.gz") || n.ends_with(".tar.zst");
            let bad = n.contains("arm64")
                || n.contains("aarch64")
                || n.contains("debug")
                || n.contains("symbols")
                || n.contains("sha256")
                || n.contains("sha512")
                || n.ends_with(".sig");
            is_archive && !bad
        })
        .collect();

    if source == Source::ProtonCachyOS {
        // Prefer x86_64_v3 when offered, then standard x86_64, then any valid archive.
        if let Some(v3) = candidates.iter().find(|a| {
            let n = a["name"].as_str().unwrap_or("").to_ascii_lowercase();
            n.contains("x86_64_v3")
        }) {
            return Some(*v3);
        }
    }
    candidates.into_iter().next()
}

pub fn is_installed(release: &Release, dest_root: &Path) -> bool {
    let stem = release.folder_stem();
    if dest_root.join(stem).join("proton").is_file() {
        return true;
    }
    // Some archives strip/rename the directory slightly (e.g. tag vs asset stem); check both.
    if dest_root.join(&release.tag).join("proton").is_file() {
        return true;
    }
    // Also check if any folder in dest_root starts with stem or tag.
    if let Ok(rd) = std::fs::read_dir(dest_root) {
        for e in rd.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if (name == stem || name == release.tag)
                    && (p.join("proton").is_file() || p.join("bin/wine").is_file())
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Downloads and extracts `release` into `dest_root` (`compatibilitytools.d`).
pub fn install_release(release: &Release, dest_root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_root)
        .map_err(|e| format!("Could not create {}: {e}", dest_root.display()))?;
    let tmp_archive = dest_root.join(format!(".{}.downloading", release.asset_name));
    let _ = std::fs::remove_file(&tmp_archive);

    let dl = Command::new("curl")
        .args([
            "-fL",
            "--connect-timeout",
            "15",
            "-A",
            "igloo/0.1",
            "-o",
        ])
        .arg(&tmp_archive)
        .arg(&release.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not start curl: {e}"))?;

    if !dl.status.success() {
        let _ = std::fs::remove_file(&tmp_archive);
        let err = String::from_utf8_lossy(&dl.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("Download failed ({})", dl.status)
        } else {
            format!("Download failed: {err}")
        });
    }

    let extract = Command::new("tar")
        .arg("-xf")
        .arg(&tmp_archive)
        .arg("-C")
        .arg(dest_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not start tar: {e}"))?;

    let _ = std::fs::remove_file(&tmp_archive);

    if !extract.status.success() {
        let err = String::from_utf8_lossy(&extract.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("Extraction failed ({})", extract.status)
        } else {
            format!("Extraction failed: {err}")
        });
    }

    Ok(dest_root.join(release.folder_stem()))
}

pub fn remove_installed(release: &Release, dest_root: &Path) -> Result<(), String> {
    for candidate in [release.folder_stem(), release.tag.as_str()] {
        let p = dest_root.join(candidate);
        if p.is_dir() {
            std::fs::remove_dir_all(&p)
                .map_err(|e| format!("Could not remove {}: {e}", p.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cachyos_and_prefers_v3_archive() {
        let sample = r#"[
          {
            "tag_name": "cachyos-10.0-20261110-slr",
            "draft": false,
            "assets": [
              {"name": "proton-cachyos-10.0-20261110-slr-arm64.tar.xz", "browser_download_url": "https://example.com/arm64.tar.xz", "size": 100},
              {"name": "proton-cachyos-10.0-20261110-slr-x86_64.tar.xz", "browser_download_url": "https://example.com/x86_64.tar.xz", "size": 400000000},
              {"name": "proton-cachyos-10.0-20261110-slr-x86_64_v3.tar.xz", "browser_download_url": "https://example.com/v3.tar.xz", "size": 410000000},
              {"name": "proton-cachyos-10.0-20261110-slr-x86_64_v3.tar.xz.sha256", "browser_download_url": "https://example.com/v3.sha256", "size": 90}
            ]
          }
        ]"#;
        let rels = parse_releases_json(Source::ProtonCachyOS, sample).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(
            rels[0].asset_name,
            "proton-cachyos-10.0-20261110-slr-x86_64_v3.tar.xz"
        );
        assert_eq!(
            rels[0].folder_stem(),
            "proton-cachyos-10.0-20261110-slr-x86_64_v3"
        );
    }

    #[test]
    fn nightly_prereleases_are_skipped() {
        let sample = r#"[
          {"tag_name": "cachyos-11.0-20261207-nightly", "draft": false, "prerelease": true,
           "assets": [{"name": "proton-cachyos-11.0-20261207-nightly-x86_64_v3-llvm.tar.xz", "browser_download_url": "https://example.com/n.tar.xz", "size": 1}]},
          {"tag_name": "cachyos-10.0-20261110-slr", "draft": false, "prerelease": false,
           "assets": [{"name": "proton-cachyos-10.0-20261110-slr-x86_64_v3.tar.xz", "browser_download_url": "https://example.com/s.tar.xz", "size": 1}]}
        ]"#;
        let rels = parse_releases_json(Source::ProtonCachyOS, sample).unwrap();
        assert_eq!(rels.len(), 1);
        assert_eq!(rels[0].tag, "cachyos-10.0-20261110-slr");
    }
}
