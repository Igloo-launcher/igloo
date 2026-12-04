//! Igloo: a small native Rust/egui game launcher with per-game internet isolation
//! and hardware-aware performance tuning.

#![forbid(unsafe_op_in_unsafe_fn)]

mod anticheat;
mod app;
mod art;
mod desktop;
mod dialogs;
mod epic;
mod icons;
mod importer;
mod jobs;
mod logo;
mod lsfg;
mod net;
mod ops;
mod optiscaler;
mod paths;
mod protondb;
mod png;
mod proton_dl;
mod runner;
mod settings;
mod sqlite;
mod system;
mod theme;
mod tune;
mod umu_db;
mod view;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Work around an X11 XIM freeze in winit/egui by stashing XMODIFIERS before initializing
    // the window, then restoring it for child game/dialog processes.
    if let Some(v) = std::env::var_os("XMODIFIERS") {
        // SAFETY: Single-threaded startup before spawning any worker threads.
        unsafe { std::env::set_var(paths::XIM_SAVED, v) };
    } else {
        unsafe { std::env::set_var(paths::XIM_SAVED, "") };
    }
    unsafe { std::env::set_var("XMODIFIERS", "@im=none") };

    // `igloo --launch <game-id>`: starts a library game through the full pipeline
    // (tuning, isolation, runners). Used by the per-game start-menu shortcuts.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--launch") {
        let id = args
            .iter()
            .position(|a| a == "--launch")
            .and_then(|i| args.get(i + 1))
            .cloned();
        let Some(id) = id else {
            eprintln!("Usage: igloo --launch <game-id>");
            std::process::exit(2);
        };
        return match app::App::launch_by_id(&id) {
            Ok(()) => Ok(()),
            Err(e) => {
                eprintln!("Launch failed: {e}");
                std::process::exit(1);
            }
        };
    }

    if std::env::args().any(|a| a == "--version") {
        println!("igloo {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // Self-install the menu entry + icons with no GUI, so it works over SSH or from a script.
    if std::env::args().any(|a| a == "--install") {
        match desktop::install() {
            Ok(exec) => {
                println!("Installed menu entry. It runs {}", exec.display());
                println!("Find \"{}\" in your menu; right-click it to pin to the panel.", desktop::DISPLAY_NAME);
                return Ok(());
            }
            Err(e) => {
                eprintln!("Install failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().any(|a| a == "--pin") {
        match desktop::pin_taskbar() {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("Pin failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().any(|a| a == "--unpin") {
        match desktop::unpin_taskbar() {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("Unpin failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().any(|a| a == "--uninstall") {
        match desktop::uninstall() {
            Ok(()) => {
                println!("Removed the menu entry and icons.");
                return Ok(());
            }
            Err(e) => {
                eprintln!("Uninstall failed: {e}");
                std::process::exit(1);
            }
        }
    }

    let icon = egui::IconData {
        rgba: logo::icon_rgba(64),
        width: 64,
        height: 64,
    };

    // Screenshot runs must not steal focus from whatever the user is doing, so they open
    // unfocused (and invisible when LAUNCHER_SHOT_QUIET is set).
    let mut viewport = egui::ViewportBuilder::default();
    if std::env::var_os("LAUNCHER_SELF_SHOT").is_some() {
        viewport = viewport.with_active(false);
        if std::env::var_os("LAUNCHER_SHOT_QUIET").is_some() {
            viewport = viewport.with_visible(false);
        }
    }

    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("Igloo")
            .with_app_id("igloo")
            .with_inner_size([1160.0, 740.0])
            .with_min_inner_size([840.0, 560.0])
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "Igloo",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
