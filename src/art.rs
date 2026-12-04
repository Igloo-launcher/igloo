//! Cover art, fetched the way Heroic does it: straight from the store CDNs, no API key.
//!
//! - Steam games use `cdn.akamai.steamstatic.com/steam/apps/<appid>/library_600x900` because the
//!   importer already knows each game's app id.
//! - Epic/GOG games use the artwork URLs the store clients already downloaded, read out of
//!   Heroic's own `store_cache` files. Nothing is asked of the user.
//!
//! The store CDNs serve JPEG. Our decoder is PNG-only on purpose (zero dependencies), so a JPEG
//! is converted through `ffmpeg` (already present on any gaming machine) and downscaled to a
//! thumbnail in the same pass. SteamGridDB stays available as an optional extra source for
//! games that have no store artwork. Only then is an API key needed.

use std::path::PathBuf;
use std::process::{Command, Stdio};

const GRIDDB: &str = "https://www.steamgriddb.com/api/v2";
/// Wide enough for the Big Picture tiles at 150% scaling without holding a 4K image in RAM.
const THUMB_W: u32 = 256;
/// The banner across the top of a game's page. Steam ships 1920x620; half of that is plenty.
const HERO_W: u32 = 960;
/// Square icon for the library rows: big enough for 24px at 200% scaling.
const ICON_W: u32 = 96;

pub fn art_dir() -> PathBuf {
    crate::paths::data_root().join("art")
}

/// Stable on-disk cache path for a game's cover, keyed by its library id or source key.
pub fn cached_path(key: &str) -> PathBuf {
    art_dir().join(format!("{}.png", crate::paths::slug(key)))
}

/// Returns the cached cover if present and non-empty.
pub fn cached(key: &str) -> Option<PathBuf> {
    let p = cached_path(key);
    (std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)).then_some(p)
}

/// Wide banner version of the same key, kept beside the portrait cover.
pub fn hero_cached_path(key: &str) -> PathBuf {
    art_dir().join(format!("hero-{}.png", crate::paths::slug(key)))
}

pub fn cached_hero(key: &str) -> Option<PathBuf> {
    let p = hero_cached_path(key);
    (std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)).then_some(p)
}

/// Square icon cut from the same store artwork, for the library list rows.
pub fn icon_cached_path(key: &str) -> PathBuf {
    art_dir().join(format!("icon-{}.png", crate::paths::slug(key)))
}

pub fn cached_icon(key: &str) -> Option<PathBuf> {
    let p = icon_cached_path(key);
    (std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)).then_some(p)
}

/// Steam's transparent title logo for the game. This is the artwork the Steam
/// library overlays on its own hero banner, so drawing it instead of our text
/// title is what makes the banner look like a proper store page.
pub fn logo_cached_path(key: &str) -> PathBuf {
    art_dir().join(format!("logo-{}.png", crate::paths::slug(key)))
}

pub fn cached_logo(key: &str) -> Option<PathBuf> {
    let p = logo_cached_path(key);
    (std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)).then_some(p)
}

/// Steam's wide library banner: the artwork across the top of a store page.
pub fn steam_hero_url(appid: u64) -> String {
    format!("https://cdn.akamai.steamstatic.com/steam/apps/{appid}/library_hero.jpg")
}

/// Steam's portrait library cover. Served without a key for every public app id.
pub fn steam_cover_url(appid: u64) -> String {
    format!("https://cdn.akamai.steamstatic.com/steam/apps/{appid}/library_600x900_2x.jpg")
}

/// Steam's transparent title logo (the game's "wordmark"): the PNG the Steam
/// library sits on top of the hero banner. Served keyless for every public app id.
pub fn steam_logo_url(appid: u64) -> String {
    format!("https://cdn.akamai.steamstatic.com/steam/apps/{appid}/logo.png")
}

/// Looks an installed game's artwork up in Heroic's on-disk store cache. `source_key` is one of
/// `epic:<app_name>`, `heroic:<app_name>`, `gog:<id>`, …; the bare name is used as a fallback
/// match so Steam-less libraries still resolve.
pub fn heroic_cover_url(name: &str, source_key: &str) -> Option<String> {
    // Portrait art first: Epic's store clients download that for the game grid.
    heroic_url(name, source_key, &["art_square", "art_cover", "image"])
}

/// Epic's `art_cover` is the wide 16:9 banner, so it is the banner's first choice.
pub fn heroic_hero_url(name: &str, source_key: &str) -> Option<String> {
    heroic_url(name, source_key, &["art_cover", "art_square", "image"])
}

fn heroic_url(name: &str, source_key: &str, fields: &[&str]) -> Option<String> {
    let app_name = source_key.split_once(':').map(|(_, r)| r).unwrap_or(source_key);
    for file in heroic_cache_files() {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if let Some(url) = art_for(&text, app_name, fields).or_else(|| art_for(&text, name, fields))
        {
            return Some(url);
        }
    }
    None
}

fn heroic_cache_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in [
        crate::paths::home().join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        crate::paths::home().join(".config/heroic"),
    ] {
        let cache = root.join("store_cache");
        for name in [
            "legendary_library.json",
            "gog_library.json",
            "nile_library.json",
        ] {
            let p = cache.join(name);
            if p.is_file() {
                out.push(p);
            }
        }
    }
    out
}

/// Finds art for one entry in a store-cache array, trying `fields` in order.
fn art_for(text: &str, wanted: &str, fields: &[&str]) -> Option<String> {
    let needle = format!("\"{wanted}\"");
    let at = text.find(&needle)?;
    // The window is generous enough for one library entry but stops at the next app_name.
    let end = text[at..]
        .find("\"app_name\"")
        .map(|i| at + i)
        .unwrap_or(text.len());
    let chunk = &text[at..end.min(at + 12_000)];
    for field in fields {
        if let Some(url) = json_string(chunk, field) {
            if url.starts_with("http") {
                return Some(url);
            }
        }
    }
    None
}

/// Reads a string field, tolerating the whitespace real store caches put around the colon
/// (`"art_square": "https://…"` in Heroic's tab-indented JSON vs `"art_square":"…"` compact).
fn json_string(text: &str, key: &str) -> Option<String> {
    const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];
    let needle = format!("\"{key}\"");
    let mut pos = 0;
    while let Some(rel) = text[pos..].find(&needle) {
        let after = pos + rel + needle.len();
        pos = after;
        let Some(rest) = text[after..].trim_start_matches(SPACE).strip_prefix(':') else {
            continue;
        };
        let Some(rest) = rest.trim_start_matches(SPACE).strip_prefix('"') else {
            continue;
        };
        return Some(rest[..rest.find('"')?].replace("\\/", "/"));
    }
    None
}

/// Converts whatever the store served into a PNG our decoder can read, downscaling it once.
/// PNG input passes through untouched; anything else (JPEG) goes through `ffmpeg`.
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    to_png_w(bytes, THUMB_W)
}

/// Same conversion at an arbitrary width, used for the wide page banner.
pub fn to_png_w(bytes: &[u8], width: u32) -> Result<Vec<u8>, String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(bytes.to_vec());
    }
    ffmpeg_filter(bytes, &format!("scale={width}:-2"))
}

/// Square version for the library rows: fills the box, then crops the overflow evenly.
pub fn to_png_icon(bytes: &[u8], size: u32) -> Result<Vec<u8>, String> {
    ffmpeg_filter(
        bytes,
        &format!("scale={size}:{size}:force_original_aspect_ratio=increase,crop={size}:{size}"),
    )
}

/// Runs one `ffmpeg` video filter over an image and returns a PNG. No passthrough: the filter
/// has to actually run, which is the point.
fn ffmpeg_filter(bytes: &[u8], filter: &str) -> Result<Vec<u8>, String> {
    if crate::runner::which("ffmpeg").is_none() {
        return Err("The store served a JPEG and ffmpeg is not installed to convert it.".into());
    }
    use std::io::Write;
    let mut child = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-vf",
            filter,
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not run ffmpeg: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg closed its input")?;
    let feed = bytes.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&feed);
    });
    let out = child
        .wait_with_output()
        .map_err(|e| format!("ffmpeg failed: {e}"))?;
    let _ = writer.join();
    if !out.status.success() || out.stdout.is_empty() {
        return Err("Could not convert the cover image.".into());
    }
    Ok(out.stdout)
}

/// Fetches a cover without asking the user for anything, then falls back to SteamGridDB only if
/// that failed and a key happens to be configured. Returns the cached PNG path.
pub fn fetch_cover(
    name: &str,
    steam_appid: Option<u64>,
    source_key: &str,
    api_key: &str,
    cache_key: &str,
) -> Result<PathBuf, String> {
    let keyless = steam_appid
        .map(steam_cover_url)
        .or_else(|| heroic_cover_url(name, source_key));
    let mut first_error = None;
    if let Some(url) = keyless {
        match download_and_cache(&url, cache_key) {
            Ok(p) => return Ok(p),
            Err(e) => first_error = Some(e),
        }
    }
    if !api_key.trim().is_empty() {
        if let Ok(p) = fetch_from_griddb(name, api_key, cache_key) {
            return Ok(p);
        }
    }
    Err(first_error.unwrap_or_else(|| "No artwork available for this game yet.".into()))
}

fn download_and_cache(url: &str, cache_key: &str) -> Result<PathBuf, String> {
    let raw = curl_bytes(url)?;
    let png = to_png(&raw)?;
    crate::png::decode(&png).map_err(|e| format!("Downloaded art is not usable: {e}"))?;
    let path = cached_path(cache_key);
    crate::paths::write_atomic(&path, &png).map_err(|e| format!("Could not cache art: {e}"))?;
    Ok(path)
}

/// The wide banner for a game's page, fetched with the same keyless sources as the cover.
/// `Err` simply means this title has no banner, so the page falls back to its compact header.
/// Steam's keyless search: the app id whose title folds exactly to the query,
/// so any game can get Steam's clean, logo-free hero art even when it came from
/// another store.
pub fn steam_search_appid(name: &str) -> Option<u64> {
    let fold = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect::<String>()
    };
    let out = std::process::Command::new("curl")
        .args([
            "-sSfL",
            "--max-time",
            "10",
            &format!("https://steamcommunity.com/actions/SearchApps/{}", name),
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    for hit in value.as_array()? {
        let hit_name = hit.get("name")?.as_str()?;
        if fold(hit_name) == fold(name) {
            // Steam reports the appid as a JSON string here.
            return hit
                .get("appid")
                .and_then(|a| a.as_u64().or_else(|| a.as_str()?.parse().ok()));
        }
    }
    None
}

pub fn fetch_hero(
    name: &str,
    steam_appid: Option<u64>,
    source_key: &str,
    cache_key: &str,
) -> Result<PathBuf, String> {
    // Steam's library_hero is the only clean wide banner (no baked-in logo), so
    // its art always fits under the banner's own title overlay. For non-Steam
    // games, resolve the Steam app id two ways: the embedded UMU database first
    // (local, instant), then Steam's own search by title. Falls back to the
    // Epic/Heroic cover otherwise.
    let appid = steam_appid.or_else(|| {
        crate::umu_db::lookup(name, if source_key.starts_with("epic:") { "egs" } else { "none" })
            .and_then(|id| id.strip_prefix("umu-").map(|a| a.parse::<u64>().ok()))
            .flatten()
    });
    // Only hit the network search when the local lookups had no answer.
    let appid = match appid {
        Some(id) => Some(id),
        None => steam_search_appid(name),
    };
    let url = appid
        .map(steam_hero_url)
        .or_else(|| heroic_hero_url(name, source_key))
        .ok_or("No banner available for this game.")?;
    let raw = match curl_bytes(&url) {
        Ok(raw) => raw,
        // A Steam-derived url may 404 for games Steam does not actually host;
        // fall through to the store's own art instead of failing the hero.
        Err(_) if steam_appid.is_none() => {
            let fallback = heroic_hero_url(name, source_key).ok_or("No banner available for this game.")?;
            curl_bytes(&fallback)?
        }
        Err(e) => return Err(e),
    };
    let png = to_png_w(&raw, HERO_W)?;
    crate::png::decode(&png).map_err(|e| format!("Downloaded banner is not usable: {e}"))?;
    let path = hero_cached_path(cache_key);
    crate::paths::write_atomic(&path, &png).map_err(|e| format!("Could not cache the banner: {e}"))?;
    Ok(path)
}

/// Steam's transparent title logo for the banner. Same appid resolution chain
/// as the hero so Epic and Heroic games get it too when Steam has the title.
/// Returns `Err` for games Steam does not host; callers fall back to text.
pub fn fetch_logo(
    name: &str,
    steam_appid: Option<u64>,
    source_key: &str,
    cache_key: &str,
) -> Result<PathBuf, String> {
    let appid = steam_appid.or_else(|| {
        crate::umu_db::lookup(name, if source_key.starts_with("epic:") { "egs" } else { "none" })
            .and_then(|id| id.strip_prefix("umu-").map(|a| a.parse::<u64>().ok()))
            .flatten()
    });
    let appid = match appid {
        Some(id) => Some(id),
        None => steam_search_appid(name),
    };
    let appid = appid.ok_or("No Steam entry for this title; the banner will show its text.")?;
    let raw = curl_bytes(&steam_logo_url(appid))?;
    // Steam serves logos as PNG; the passthrough branch in to_png_w keeps them exact.
    if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Steam did not serve a PNG logo for this title.".into());
    }
    crate::png::decode(&raw).map_err(|e| format!("Downloaded logo is not usable: {e}"))?;
    let path = logo_cached_path(cache_key);
    crate::paths::write_atomic(&path, &raw).map_err(|e| format!("Could not cache the logo: {e}"))?;
    Ok(path)
}

/// Square icon for a library row. Same keyless sources as the cover, centre-cropped.
pub fn fetch_icon(
    name: &str,
    steam_appid: Option<u64>,
    source_key: &str,
    cache_key: &str,
) -> Result<PathBuf, String> {
    let url = steam_appid
        .map(steam_cover_url)
        .or_else(|| heroic_cover_url(name, source_key))
        .ok_or("No artwork available for this game yet.")?;
    let raw = curl_bytes(&url)?;
    let png = to_png_icon(&raw, ICON_W)?;
    crate::png::decode(&png).map_err(|e| format!("Downloaded icon is not usable: {e}"))?;
    let path = icon_cached_path(cache_key);
    crate::paths::write_atomic(&path, &png).map_err(|e| format!("Could not cache the icon: {e}"))?;
    Ok(path)
}

/// Optional extra source, used only when the store itself had nothing for this title.
fn fetch_from_griddb(name: &str, api_key: &str, cache_key: &str) -> Result<PathBuf, String> {
    let term = urlencode(name.trim());
    if term.is_empty() {
        return Err("Empty game name.".into());
    }
    let search = curl_text(&format!("{GRIDDB}/search/autocomplete/{term}"), Some(api_key))?;
    let id = first_data_id(&search).ok_or("No SteamGridDB match for this name.")?;
    let grids = curl_text(
        &format!("{GRIDDB}/grids/game/{id}?formats=png&types=static&limit=16&nsfw=false"),
        Some(api_key),
    )?;
    let url = first_png_url(&grids).ok_or("No PNG cover available for this game.")?;
    let bytes = curl_bytes(&url)?;
    crate::png::decode(&bytes).map_err(|e| format!("Downloaded art is not usable: {e}"))?;
    let path = cached_path(cache_key);
    crate::paths::write_atomic(&path, &bytes).map_err(|e| format!("Could not cache art: {e}"))?;
    Ok(path)
}

fn curl_text(url: &str, bearer: Option<&str>) -> Result<String, String> {
    let mut c = Command::new("curl");
    c.args(["-sSL", "--max-time", "20"]);
    if let Some(k) = bearer {
        c.arg("-H").arg(format!("Authorization: Bearer {k}"));
    }
    let out = c
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl not available: {e}"))?;
    if !out.status.success() {
        return Err(format!("Request failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn curl_bytes(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["-sSL", "--max-time", "30", "-A", "igloo"])
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("curl not available: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("Could not download the cover image.".into());
    }
    Ok(out.stdout)
}

/// Minimal percent-encoding for a path segment.
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// First `"id":NNN` inside the response (the top object in `data`).
fn first_data_id(json: &str) -> Option<u64> {
    let data = json.find("\"data\"").map(|i| &json[i..]).unwrap_or(json);
    let pat = "\"id\":";
    let i = data.find(pat)? + pat.len();
    let digits: String = data[i..]
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// First `"url":"…"` value ending in `.png` (thumbnails use a different `"thumb"` key).
fn first_png_url(json: &str) -> Option<String> {
    let needle = "\"url\":\"";
    let mut pos = 0;
    while let Some(rel) = json[pos..].find(needle) {
        let start = pos + rel + needle.len();
        let end = start + json[start..].find('"')?;
        let url = json[start..end].replace("\\/", "/");
        if url.to_ascii_lowercase().ends_with(".png") {
            return Some(url);
        }
        pos = end;
    }
    None
}

/// Headless proof: an Epic game with no appid resolves a clean Steam hero.
#[test]
#[ignore]
fn epic_hero_resolves_a_clean_steam_banner_for_brotato_too() -> Result<(), Box<dyn std::error::Error>> {
    // Brotato is not in the UMU database: the Steam search fallback must find it.
    let path = fetch_hero("Brotato", None, "epic:brotato", "test-brotato")?;
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let img = crate::png::decode(&bytes).map_err(|e| e.to_string())?;
    let ratio = img.width as f32 / img.height as f32;
    assert!(ratio > 2.4, "hero should be a wide Steam banner, got {}x{}", img.width, img.height);
    Ok(())
}

/// Headless proof: an Epic game with no appid resolves a clean Steam hero.
#[test]
#[ignore]
fn epic_hero_resolves_a_clean_steam_banner() -> Result<(), Box<dyn std::error::Error>> {
    let path = fetch_hero("Rocket League", None, "epic:Sugar", "test-rocket-league")?;
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let img = crate::png::decode(&bytes).map_err(|e| e.to_string())?;
    // Steam heroes are ~1920x620; the Epic wide box is 2560x1440. A wide result
    // proves the clean Steam banner was fetched instead of the logo-baked cover.
    let ratio = img.width as f32 / img.height as f32;
    assert!(ratio > 2.4, "hero should be a wide Steam banner, got {}x{}", img.width, img.height);
    Ok(())
}

/// Headless proof for the Epic page's Compatibility row: a title with no
/// Steam app id in the library (Brotato) still resolves to its Steam twin by
/// name, and ProtonDB then has a rating for that id.
#[test]
#[ignore]
fn epic_title_resolves_its_steam_twin_and_rating() {
    let appid = steam_search_appid("Brotato");
    assert_eq!(appid, Some(1942280));
    let summary = crate::protondb::summary(1942280).expect("ProtonDB should have a Brotato rating");
    assert!(summary.known(), "rating should be usable, got {summary:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_cover_needs_no_key_and_uses_the_app_id() {
        let url = steam_cover_url(440);
        assert!(url.contains("/steam/apps/440/"));
        assert!(url.ends_with(".jpg"));
    }

    #[test]
    fn steam_hero_needs_no_key_and_uses_the_app_id() {
        let url = steam_hero_url(4000);
        assert!(url.contains("/steam/apps/4000/"));
        assert!(url.ends_with("library_hero.jpg"));
    }

    #[test]
    fn portrait_and_banner_each_prefer_their_own_shape() {
        let json = r#"{"library":[
            {"app_name":"Sugar","art_cover":"https://cdn1.epicgames.com/wide","art_square":"https://cdn1.epicgames.com/tall"}
        ]}"#;
        let portrait = &["art_square", "art_cover", "image"];
        let wide = &["art_cover", "art_square", "image"];
        assert_eq!(
            art_for(json, "Sugar", portrait).as_deref(),
            Some("https://cdn1.epicgames.com/tall")
        );
        assert_eq!(
            art_for(json, "Sugar", wide).as_deref(),
            Some("https://cdn1.epicgames.com/wide")
        );
    }

    #[test]
    fn picks_portrait_square_art_from_heroic_cache() {
        let json = r#"{"library":[
            {"app_name":"Sugar","title":"Rocket League®","art_cover":"https://cdn1.epicgames.com/wide","art_square":"https://cdn1.epicgames.com/tall"},
            {"app_name":"Other","title":"Other Game","art_cover":"https://cdn1.epicgames.com/o"}
        ]}"#;
        let fields = &["art_square", "art_cover", "image"];
        assert_eq!(
            art_for(json, "Sugar", fields).as_deref(),
            Some("https://cdn1.epicgames.com/tall")
        );
        // Falls back to the wide cover when there is no portrait art.
        assert_eq!(
            art_for(json, "Other", fields).as_deref(),
            Some("https://cdn1.epicgames.com/o")
        );
        assert_eq!(art_for(json, "Missing", fields), None);
    }

    #[test]
    fn parses_real_heroic_key_spacing_after_colon() {
        // Heroic writes tab-indented JSON with a space after the colon; the compact form above
        // is what our own fixtures used, and both must parse.
        let json = "\t{\n\t\t\"library\": [\n\t\t\t{\n\t\t\t\t\"app_name\": \"Sugar\",\n\t\t\t\t\"art_cover\": \"https://cdn1.epicgames.com/wide\",\n\t\t\t\t\"art_square\": \"https://cdn1.epicgames.com/tall\"\n\t\t\t},\n\t\t\t{\n\t\t\t\t\"app_name\": \"Other\"\n\t\t\t}\n\t\t]\n\t}";
        let fields = &["art_square", "art_cover", "image"];
        assert_eq!(
            art_for(json, "Sugar", fields).as_deref(),
            Some("https://cdn1.epicgames.com/tall")
        );
        assert_eq!(art_for(json, "Other", fields), None);
    }

    #[test]
    fn png_input_passes_through_unchanged() {
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        assert_eq!(to_png(&png).unwrap(), png);
    }

    #[test]
    fn extracts_first_game_id_from_search() {
        let json = r#"{"success":true,"data":[{"id":5247936,"name":"Half-Life","types":["steam"]},{"id":13,"name":"Half-Life 2"}]}"#;
        assert_eq!(first_data_id(json), Some(5247936));
        assert_eq!(first_data_id(r#"{"success":true,"data":[]}"#), None);
    }

    #[test]
    fn picks_first_png_url_skipping_thumbs_and_jpg() {
        let json = r#"{"data":[
            {"id":1,"url":"https:\/\/cdn2.steamgriddb.com\/grid\/abc.png","thumb":"https:\/\/cdn2.steamgriddb.com\/thumb\/abc.jpg"},
            {"id":2,"url":"https://cdn2.steamgriddb.com/grid/def.jpg"}
        ]}"#;
        assert_eq!(
            first_png_url(json).as_deref(),
            Some("https://cdn2.steamgriddb.com/grid/abc.png")
        );
        assert_eq!(first_png_url(r#"{"data":[{"url":"https://x/y.jpg"}]}"#), None);
    }

    #[test]
    fn urlencodes_spaces_and_symbols() {
        assert_eq!(urlencode("Grand Theft Auto V"), "Grand%20Theft%20Auto%20V");
        assert_eq!(urlencode("Half-Life_2.0~"), "Half-Life_2.0~");
    }

    #[test]
    fn cache_path_is_stable_and_scoped() {
        let a = cached_path("steam:440");
        assert!(a.ends_with(format!("{}.png", crate::paths::slug("steam:440"))));
        assert_eq!(a, cached_path("steam:440"));
    }
}
