//! ProtonDB ratings for Steam games.
//!
//! ProtonDB publishes a small keyless JSON summary per Steam app id, so the launcher can say
//! how a game actually behaves under Proton before a download is spent on it:
//!
//! ```text
//! GET https://www.protondb.com/api/v1/reports/summaries/<appid>.json
//! {"bestReportedTier":"platinum","confidence":"strong","score":0.32,
//!  "tier":"silver","total":393,"trendingTier":"silver"}
//! ```
//!
//! The site's own badge artwork is not reachable by URL and the page is a JavaScript app, so
//! the tier pill is drawn by the UI instead of downloaded. The rating itself is the only
//! thing taken from the network.

use eframe::egui;
use std::process::Command;

/// One ProtonDB report summary. `tier` is the headline rating, `best` the best tier anyone
/// reported, `total` the number of reports behind it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub tier: String,
    pub best: String,
    pub total: u64,
    pub confidence: String,
    pub score: f64,
}

impl Summary {
    /// True when there is a rating worth showing.
    pub fn known(&self) -> bool {
        !self.tier.is_empty() || self.total > 0
    }

    /// Title-cased tier, e.g. "Silver".
    pub fn tier_label(&self) -> String {
        let mut chars = self.tier.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    }

    /// Colour used for the tier pill. ProtonDB's own palette, muted a little so it does not
    /// shout next to a monochrome UI.
    pub fn tier_color(&self) -> egui::Color32 {
        match self.tier.as_str() {
            "platinum" => egui::Color32::from_rgb(140, 190, 220),
            "gold" => egui::Color32::from_rgb(214, 178, 92),
            "silver" => egui::Color32::from_rgb(168, 178, 188),
            "bronze" => egui::Color32::from_rgb(182, 124, 84),
            "borked" => egui::Color32::from_rgb(190, 96, 96),
            _ => egui::Color32::from_rgb(110, 110, 118),
        }
    }
}

/// Read the summary out of ProtonDB's JSON. Kept separate so it can be tested offline.
pub fn parse(text: &str) -> Result<Summary, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "ProtonDB sent something unreadable".to_string())?;
    let str_of = |key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let summary = Summary {
        tier: str_of("tier").to_lowercase(),
        best: str_of("bestReportedTier").to_lowercase(),
        total: value.get("total").and_then(|v| v.as_u64()).unwrap_or(0),
        confidence: str_of("confidence"),
        score: value.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0),
    };
    if !summary.known() {
        return Err("no ProtonDB rating for this game yet".to_string());
    }
    Ok(summary)
}

/// Cached summary file: `data_root/protondb/<appid>.json`, so a rating survives a restart
/// and the network is only used when it is missing or older than a week.
pub fn cached_path(appid: u64) -> std::path::PathBuf {
    crate::paths::data_root().join("protondb").join(format!("{appid}.json"))
}

/// Seconds any cached rating stays fresh.
pub const FRESH_SECS: u64 = 7 * 24 * 3600;

/// A cached summary, when one exists and is still fresh.
pub fn cached(appid: u64) -> Option<Summary> {
    let path = cached_path(appid);
    let meta = std::fs::metadata(&path).ok()?;
    let age = meta
        .modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs())
        .unwrap_or(u64::MAX);
    if age > FRESH_SECS {
        return None;
    }
    parse(&std::fs::read_to_string(path).ok()?).ok()
}

/// Store a summary so the next run does not hit the network.
pub fn remember(appid: u64, text: &str) {
    let path = cached_path(appid);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = crate::paths::write_atomic(&path, text.as_bytes());
}

/// Convenience: cache first, network second.
pub fn summary(appid: u64) -> Result<Summary, String> {
    if let Some(hit) = cached(appid) {
        return Ok(hit);
    }
    let raw = fetch_raw(appid)?;
    let parsed = parse(&raw)?;
    remember(appid, &raw);
    Ok(parsed)
}

fn fetch_raw(appid: u64) -> Result<String, String> {
    let url = format!("https://www.protondb.com/api/v1/reports/summaries/{appid}.json");
    let out = Command::new("curl")
        .args([
            "-sSfL",
            "--max-time",
            "12",
            "-A",
            "igloo",
            "-H",
            "Accept: application/json",
            &url,
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("curl could not be started: {e}"))?;
    if !out.status.success() {
        return Err("no ProtonDB rating for this game yet".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Refresh the cache for one game without waiting on it (used by the UI's background thread).

#[cfg(test)]
mod tests {
    use super::{parse, Summary};

    #[test]
    fn reads_a_real_summary() {
        let s = parse(
            r#"{"bestReportedTier":"platinum","confidence":"strong","score":0.32,
                "tier":"silver","total":393,"trendingTier":"silver"}"#,
        )
        .unwrap();
        assert_eq!(s.tier, "silver");
        assert_eq!(s.best, "platinum");
        assert_eq!(s.total, 393);
        assert!(s.known());
        assert_eq!(s.tier_label(), "Silver");
    }

    #[test]
    fn empty_or_broken_payloads_are_not_ratings() {
        assert!(parse("{}").is_err());
        assert!(parse("not json").is_err());
        assert!(!Summary::default().known());
    }
}
