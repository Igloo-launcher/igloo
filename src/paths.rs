//! Storage paths, atomic writes, XIM restore, and disk helpers.

use std::path::{Path, PathBuf};

pub const FOLDER: &str = "igloo";
/// The folder this launcher used before it was named. Moved over on first start.
const LEGACY_FOLDER: &str = "linux-launcher";
pub const XIM_SAVED: &str = "LAUNCHER_SAVED_XMODIFIERS";

pub fn restore_input_method(c: &mut std::process::Command) {
    if let Some(v) = std::env::var_os(XIM_SAVED) {
        if v.is_empty() {
            c.env_remove("XMODIFIERS");
        } else {
            c.env("XMODIFIERS", v);
        }
        c.env_remove(XIM_SAVED);
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| ".".into())
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
pub fn share_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".local").join("share"))
}

/// A rename should not lose the library, so the old folder is adopted once.
fn adopt_legacy_folder(root: &Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let old = share_dir().join(LEGACY_FOLDER);
        if !root.exists() && old.is_dir() {
            let _ = std::fs::rename(&old, root);
        }
    });
}

pub fn data_root() -> PathBuf {
    let root = share_dir().join(FOLDER);
    adopt_legacy_folder(&root);
    root
}

pub fn settings_file() -> PathBuf {
    data_root().join("settings.json")
}

pub fn library_file() -> PathBuf {
    data_root().join("games.json")
}

pub fn prefixes_dir() -> PathBuf {
    data_root().join("prefixes")
}

pub fn logs_dir() -> PathBuf {
    data_root().join("logs")
}

pub fn lsfg_dir() -> PathBuf {
    data_root().join("lsfg")
}

pub fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        format!("game-{:08x}", fnv(name.as_bytes()) as u32)
    } else {
        format!("{trimmed}-{:04x}", (fnv(name.as_bytes()) & 0xffff) as u16)
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn scrub(text: &str) -> String {
    let home = home().display().to_string();
    let mut out = if home.len() > 1 {
        text.replace(&home, "~")
    } else {
        text.to_owned()
    };
    if let Ok(user) = std::env::var("USER") {
        if user.len() > 2 {
            out = out.replace(&user, "<user>");
        }
    }
    out
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[allow(dead_code)]
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// A throughput, e.g. `24.5 MB/s`, from a bytes-per-second value.
pub fn human_rate(bytes_per_sec: f64) -> String {
    format!("{}/s", human_bytes(bytes_per_sec.max(0.0) as u64))
}

/// `01:23` for under an hour, `1:02:03` beyond it.
pub fn hms(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[allow(dead_code)]
pub fn dir_size(p: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn ago(secs: u64) -> String {
    let d = now_secs().saturating_sub(secs);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => plural(d / 60, "minute"),
        3600..=86399 => plural(d / 3600, "hour"),
        _ => plural(d / 86400, "day"),
    }
}

/// A short local-ish date and time: `11/12/2026 12:46`. Uses UTC; the exact hour is not
/// important for a download history, and this keeps the zone data out of the build.
pub fn date(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{d:02}/{m:02}/{y} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Howard Hinnant's days-to-civil algorithm (proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn plural(n: u64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_safe_and_distinct() {
        let a = slug("Cyberpunk 2077");
        let b = slug("Cyberpunk 2077!");
        assert!(a.starts_with("cyberpunk-2077-"));
        assert_ne!(a, b);
    }

    #[test]
    fn bytes_format_cleanly() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn dates_convert_from_epoch_days() {
        // 1970-01-01, and 2026-12-11 12:46 UTC.
        assert_eq!(date(0), "01/01/1970 00:00");
        assert_eq!(date(1_796_993_160), "11/12/2026 12:46");
    }

    #[test]
    fn rates_and_durations_read_naturally() {
        assert_eq!(human_rate(1024.0 * 1024.0), "1.0 MB/s");
        assert_eq!(human_rate(0.0), "0 B/s");
        assert_eq!(hms(9), "00:09");
        assert_eq!(hms(83), "01:23");
        assert_eq!(hms(3723), "1:02:03");
    }
}
