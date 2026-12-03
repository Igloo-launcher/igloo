//! The UMU game database, embedded from Open-Wine-Components/umu-database (public
//! domain-style listing of title/store -> umu id). umu-run only applies its
//! per-game fixes and Epic online handling when it gets a `GAMEID` it recognises
//! and a real `STORE`; passing the library slug with `STORE=none` made every
//! non-Steam game an "UNKNOWN" that launched without any of that.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The embedded database (CSV: TITLE,STORE,CODENAME,UMU_ID,...).
pub const DATABASE: &str = include_str!("../assets/umu-database.csv");

/// Title and store, folded to lowercase alphanumerics so `Rocket League®`
/// matches `rocket league` and store spellings do not matter.
fn key(title: &str, store: &str) -> String {
    let fold = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect::<String>()
    };
    format!("{}\n{}", fold(title), fold(store))
}

/// The full table, keyed by folded "title\nstore".
fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for record in DATABASE.lines().skip(1) {
            // Comma-separated with optional trailing columns; the first four fields
            // are TITLE, STORE, CODENAME, UMU_ID and no title contains a comma.
            let mut parts = record.split(',');
            let (Some(title), Some(store), Some(codename), Some(umu_id)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            map.insert(key(title, store), umu_id.to_string());
            if !codename.is_empty() {
                map.insert(key(codename, store), umu_id.to_string());
            }
        }
        map
    })
}

/// The UMU id for a game title on a store ("egs" for the Epic Games Store,
/// "gog", "amazon", ...), or `None` when the database has no such entry.
pub fn lookup(title: &str, store: &str) -> Option<String> {
    table().get(&key(title, store)).cloned()
}

/// The UMU id for a store's internal codename (Epic's `app_name`, e.g. `Sugar`)
/// plus a store. umu's own API answers these lookups the same way; the table
/// carries the CODENAME column for it.
pub fn lookup_codename(codename: &str, store: &str) -> Option<String> {
    table().get(&key(codename, store)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_rocket_league_for_the_epic_store() {
        // The game that launched as an UNKNOWN without this lookup.
        assert_eq!(
            lookup("Rocket League\u{00ae}", "egs").as_deref(),
            Some("umu-252950")
        );
        // Folding makes the trademark symbol and case irrelevant.
        assert_eq!(lookup("rocket league", "EGS").as_deref(), Some("umu-252950"));
    }

    #[test]
    fn store_must_match() {
        // The same title exists under several stores; the store picks the row.
        assert!(lookup("Rocket League", "gog").is_none());
        assert!(lookup("A game that is not in the database", "egs").is_none());
    }

    #[test]
    fn gog_titles_resolve_their_umu_ids() {
        assert_eq!(lookup("Age of Wonders", "gog").as_deref(), Some("umu-61500"));
    }

    #[test]
    fn epic_codenames_resolve_their_umu_ids() {
        // Sugar is Rocket League's Epic app_name; Heroic resolves umu ids the
        // same way (codename + store).
        assert_eq!(lookup_codename("Sugar", "egs").as_deref(), Some("umu-252950"));
        assert!(lookup_codename("not-a-codename", "egs").is_none());
    }
}
