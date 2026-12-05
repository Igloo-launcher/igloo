//! Desktop integration: install a freedesktop `.desktop` entry + icons so the launcher
//! shows up in the application menu and can be pinned to the panel/taskbar.
//!
//! Zero dependencies and no shell scripts: the binary installs itself. It copies its own
//! executable to `~/.local/bin`, rasterises the hand-drawn logo at several icon sizes with
//! `logo::icon_rgba` + `app::write_png`, writes the `.desktop` file to
//! `~/.local/share/applications`, and best-effort refreshes the desktop/icon caches.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Matches `ViewportBuilder::with_app_id` in main.rs so `StartupWMClass` lets the panel
/// associate the running window with this entry (required for pinning on Cinnamon/GNOME/KDE).
pub const APP_ID: &str = "igloo";
pub const DISPLAY_NAME: &str = "Igloo";
// The small ones matter: a menu entry or a dock at 24 px looks softer when it has to
// downscale a 32 px PNG instead of picking a native one.
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::paths::home().join(".local/share"))
}

pub fn applications_dir() -> PathBuf {
    data_home().join("applications")
}

pub fn desktop_file() -> PathBuf {
    applications_dir().join(format!("{APP_ID}.desktop"))
}

fn bin_target() -> PathBuf {
    crate::paths::home().join(".local/bin").join(APP_ID)
}

fn icon_file(size: u32) -> PathBuf {
    data_home().join(format!("icons/hicolor/{size}x{size}/apps/{APP_ID}.png"))
}

/// True once the menu entry exists on disk.
pub fn installed() -> bool {
    desktop_file().is_file()
}

/// Installs (or refreshes) the menu entry and icons. Returns the path of the installed
/// executable that the entry points at.
pub fn install() -> Result<PathBuf, String> {
    let exe = install_binary()?;
    install_icons()?;
    write_desktop_entry(&exe)?;
    refresh_caches();
    Ok(exe)
}

/// Removes the menu entry, icons, and the copied executable.
pub fn uninstall() -> Result<(), String> {
    let _ = std::fs::remove_file(desktop_file());
    remove_game_shortcuts();
    for size in ICON_SIZES {
        let _ = std::fs::remove_file(icon_file(size));
    }
    // Only remove our own copied binary, never the one currently running from the build tree.
    let bin = bin_target();
    if let Ok(running) = std::env::current_exe() {
        if same_file(&running, &bin) {
            return Err(
                "The menu copy is the one currently running; it was left in place. Close it and remove it again, or delete ~/.local/bin/igloo manually."
                    .into(),
            );
        }
    }
    let _ = std::fs::remove_file(&bin);
    refresh_caches();
    Ok(())
}

/// The `.desktop` id a panel pins, e.g. `igloo.desktop`.
fn desktop_id() -> String {
    format!("{APP_ID}.desktop")
}

/// Every desktop that keeps a pinned-app list in gsettings. Cinnamon is first because that is
/// what Linux Mint ships; the rest cover GNOME, KDE-adjacent and Ubuntu panels.
const FAVORITES_SCHEMAS: [&str; 4] = [
    "org.cinnamon",
    "org.gnome.shell",
    "org.ukui.panel",
    "org.deepin.dde.dock",
];

fn favorites_schema() -> Option<&'static str> {
    crate::runner::which("gsettings")?;
    FAVORITES_SCHEMAS
        .into_iter()
        .find(|s| read_favorites(s).is_some())
}

fn gsettings_out(args: &[&str]) -> Option<String> {
    let out = Command::new("gsettings")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read_favorites(schema: &str) -> Option<Vec<String>> {
    let text = gsettings_out(&["get", schema, "favorite-apps"])?;
    Some(parse_gvariant_list(&text))
}

/// Parses a GVariant list of strings: `['a.desktop', 'b.desktop']`.
fn parse_gvariant_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else {
            break;
        };
        out.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    out
}

fn format_gvariant_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|i| format!("'{i}'")).collect();
    format!("[{}]", quoted.join(", "))
}

fn write_favorites(schema: &str, items: &[String]) -> Result<(), String> {
    let value = format_gvariant_list(items);
    let out = Command::new("gsettings")
        .args(["set", schema, "favorite-apps", &value])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run gsettings: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "The panel refused the change: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// True when the panel already keeps this app in its pinned list.
pub fn taskbar_pinned() -> bool {
    favorites_schema()
        .and_then(|s| read_favorites(s))
        .is_some_and(|items| items.iter().any(|i| i == &desktop_id()))
}

/// Pins the launcher to the panel/taskbar. Installs the menu entry first, since a panel can
/// only pin an application the desktop already knows about.
pub fn pin_taskbar() -> Result<String, String> {
    let schema = favorites_schema().ok_or(
        "This desktop keeps its pinned apps somewhere this launcher cannot reach. \
         Drag the icon from the menu onto the panel instead.",
    )?;
    install()?;
    let mut items = read_favorites(schema).unwrap_or_default();
    let id = desktop_id();
    if !items.iter().any(|i| i == &id) {
        items.push(id);
        write_favorites(schema, &items)?;
    }
    refresh_caches();
    Ok(format!("Pinned to the {}.", panel_name(schema)))
}

/// Removes the launcher from the panel/taskbar without touching the menu entry.
pub fn unpin_taskbar() -> Result<String, String> {
    let schema = favorites_schema().ok_or("This desktop has no pinned-app list to edit.")?;
    let mut items = read_favorites(schema).unwrap_or_default();
    let id = desktop_id();
    let before = items.len();
    items.retain(|i| i != &id);
    if items.len() == before {
        return Ok("It was not pinned to the panel.".into());
    }
    write_favorites(schema, &items)?;
    Ok(format!("Unpinned from the {}.", panel_name(schema)))
}

fn panel_name(schema: &str) -> &'static str {
    match schema {
        "org.cinnamon" => "panel",
        "org.gnome.shell" => "dash",
        "org.ukui.panel" => "panel",
        "org.deepin.dde.dock" => "dock",
        _ => "panel",
    }
}

/// Copies the running executable into `~/.local/bin` so the menu entry survives a `cargo
/// clean` or a moved build tree. If we are already running from there, reuse it in place.
fn install_binary() -> Result<PathBuf, String> {
    let current =
        std::env::current_exe().map_err(|e| format!("Could not find this program's path: {e}"))?;
    let target = bin_target();
    if same_file(&current, &target) {
        return Ok(target);
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    // Write to a temp name then rename so a running copy is never truncated mid-launch.
    let tmp = target.with_extension("new");
    std::fs::copy(&current, &tmp)
        .map_err(|e| format!("Could not copy the program to {}: {e}", tmp.display()))?;
    make_executable(&tmp);
    std::fs::rename(&tmp, &target)
        .map_err(|e| format!("Could not install the program to {}: {e}", target.display()))?;
    Ok(target)
}

fn install_icons() -> Result<(), String> {
    for size in ICON_SIZES {
        let path = icon_file(size);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let rgba = crate::logo::icon_rgba(size);
        crate::app::write_png(&path, size, size, &rgba)
            .map_err(|e| format!("Could not write icon {}: {e}", path.display()))?;
    }
    Ok(())
}

fn write_desktop_entry(exec: &Path) -> Result<(), String> {
    let dir = applications_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name={DISPLAY_NAME}\n\
         GenericName=Game Launcher\n\
         Comment=A fast native Linux game launcher with per-game internet isolation and hardware auto-tuning\n\
         Exec={exec} %U\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Game;\n\
         Keywords=game;games;proton;wine;umu;launcher;\n\
         StartupNotify=true\n\
         StartupWMClass={APP_ID}\n",
        exec = exec.display(),
    );
    crate::paths::write_atomic(&desktop_file(), entry.as_bytes())
        .map_err(|e| format!("Could not write the menu entry: {e}"))?;
    make_executable(&desktop_file());
    Ok(())
}


/// A per-game `.desktop` entry: `igloo-game-<id>.desktop` with Exec pointing at
/// `igloo --launch <id>`, so the menu launches the game through the launcher's
/// full pipeline (tuning, isolation, runners).
pub fn game_desktop_file(id: &str) -> PathBuf {
    applications_dir().join(format!("{APP_ID}-game-{id}.desktop"))
}

pub fn game_shortcut_exists(id: &str) -> bool {
    game_desktop_file(id).is_file()
}

/// Writes the per-game start-menu entry. The saved game name is shown; escaping
/// is trivial because ids are slugs.
pub fn install_game_shortcut(name: &str, id: &str) -> Result<(), String> {
    let exec = bin_target();
    if !exec.is_file() {
        return Err("Igloo is not installed to the menu yet; run igloo --install first.".into());
    }
    let dir = applications_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    // Prefer the game's own cached icon (the same one the sidebar uses); fall
    // back to Igloo's icon when there is none.
    // Library ids are already slugs. Running them through `slug()` again would
    // append a second hash ("brotato-9e6c" -> "brotato-9e6c-8e22"), and `--launch`
    // then failed with "No game with id". Use the id verbatim.
    let game_icon = crate::art::icon_cached_path(&id);
    let icon_name = if game_icon.is_file() {
        let icon_dir = data_home().join("icons/hicolor/256x256/apps");
        std::fs::create_dir_all(&icon_dir)
            .map_err(|e| format!("Could not create {}: {e}", icon_dir.display()))?;
        let target = icon_dir.join(format!("{}.png", game_icon_name(id)));
        std::fs::copy(&game_icon, &target)
            .map_err(|e| format!("Could not copy the game icon: {e}"))?;
        game_icon_name(id)
    } else {
        APP_ID.to_string()
    };
    let safe_name = name.replace('\n', " ").replace('\r', " ");
    // No StartupWMClass: `igloo --launch <id>` never opens an Igloo window - it
    // execs the game directly - and sharing the main window's WMClass here would
    // make the desktop pick this shortcut's icon for the running Igloo app.
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name={name}\n\
         Comment={DISPLAY_NAME}: {safe_name}\n\
         Exec={exec} --launch {id}\n\
         Icon={icon_name}\n\
         Terminal=false\n\
         Categories=Game;\n\
         StartupNotify=false\n",
        exec = exec.display(),
        icon_name = icon_name,
        name = safe_name,
        id = id,
    );
    crate::paths::write_atomic(&game_desktop_file(id), entry.as_bytes())
        .map_err(|e| format!("Could not write the shortcut: {e}"))?;
    make_executable(&game_desktop_file(id));
    refresh_caches();
    Ok(())
}

/// Icon file/theme name for a game's shortcut. Library ids are already slugs, so
/// this must not run them through `slug()` again (that appended a second hash and
/// produced an id `--launch` could not find).
pub fn game_icon_name(id: &str) -> String {
    format!("{APP_ID}-game-{id}")
}

pub fn remove_game_shortcut(id: &str) -> Result<(), String> {
    let path = game_desktop_file(id);
    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| format!("Could not remove the shortcut: {e}"))?;
        let icon_path = data_home()
            .join("icons/hicolor/256x256/apps")
            .join(format!("{APP_ID}-game-{id}.png"));
        let _ = std::fs::remove_file(&icon_path);
        // Older builds named the icon with a doubly-slugged id; clear that too so
        // an upgraded install does not keep an orphan PNG around.
        let legacy = data_home()
            .join("icons/hicolor/256x256/apps")
            .join(format!("{APP_ID}-game-{}.png", crate::paths::slug(id)));
        let _ = std::fs::remove_file(legacy);
        refresh_caches();
    }
    Ok(())
}

/// Removes every per-game shortcut (used by --uninstall).
fn remove_game_shortcuts() {
    if let Ok(rd) = std::fs::read_dir(applications_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(&format!("{APP_ID}-game-")) && n.ends_with(".desktop") {
                let _ = std::fs::remove_file(applications_dir().join(n));
            }
        }
    }
    let icon_dir = data_home().join("icons/hicolor/256x256/apps");
    if let Ok(rd) = std::fs::read_dir(&icon_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(&format!("{APP_ID}-game-")) && n.ends_with(".png") {
                let _ = std::fs::remove_file(icon_dir.join(n));
            }
        }
    }
}

/// Best-effort: lets menus/panels pick up the new entry and icon without a re-login. Any
/// missing tool is simply skipped.
fn refresh_caches() {
    run_quiet("update-desktop-database", &[applications_dir()]);
    run_quiet(
        "gtk-update-icon-cache",
        &[
            PathBuf::from("-f"),
            PathBuf::from("-t"),
            data_home().join("icons/hicolor"),
        ],
    );
}

fn run_quiet(cmd: &str, args: &[PathBuf]) {
    if crate::runner::which(cmd).is_none() {
        return;
    }
    let _ = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o755);
        let _ = std::fs::set_permissions(path, perms);
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_names_use_the_library_id_as_is() {
        // Regression: slug() appends a hash, so slugging an id that already is a
        // slug produced "brotato-9e6c-8e22" and the start menu entry failed with
        // "No game with id ...".
        assert_eq!(game_icon_name("brotato-9e6c"), "igloo-game-brotato-9e6c");
        assert_eq!(
            game_desktop_file("brotato-9e6c").file_name().unwrap(),
            "igloo-game-brotato-9e6c.desktop"
        );
    }

    // One test (not two) so the process-global XDG_DATA_HOME override is set and cleared
    // exactly once, with no parallel race against another test reading the same var.
    #[test]
    fn entry_and_icons_install_correctly() {
        let dir = std::env::temp_dir().join(format!("launcher-desktop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("XDG_DATA_HOME", &dir);

        // The panel can only pin a window it can tie back to the entry, which needs
        // StartupWMClass to equal the viewport app id, and an absolute Exec.
        let exec = dir.join("bin/igloo");
        write_desktop_entry(&exec).unwrap();
        let text = std::fs::read_to_string(desktop_file()).unwrap();
        assert!(text.contains(&format!("StartupWMClass={APP_ID}")));
        assert!(text.contains(&format!("Icon={APP_ID}")));
        assert!(text.contains(&format!("Exec={} %U", exec.display())));
        assert!(text.contains("Categories=Game;"));
        assert!(installed());

        install_icons().unwrap();
        for size in ICON_SIZES {
            let path = icon_file(size);
            assert!(path.is_file(), "missing icon {}", path.display());
            // PNG magic, so we know write_png actually produced an image.
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        }

        std::env::remove_var("XDG_DATA_HOME");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gvariant_lists_round_trip() {
        let items = parse_gvariant_list("['a.desktop', 'b.desktop']");
        assert_eq!(items, vec!["a.desktop", "b.desktop"]);
        assert_eq!(
            format_gvariant_list(&items),
            "['a.desktop', 'b.desktop']"
        );
        assert!(parse_gvariant_list("@as []").is_empty());
    }
}
