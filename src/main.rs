//! Igloo: a small native Rust/egui game launcher with per-game internet isolation
//! and hardware-aware performance tuning.

#![forbid(unsafe_op_in_unsafe_fn)]

mod anticheat;
mod app;
mod art;
mod cli;
mod deps;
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
    // `igloo --cli <command>`: everything below this point starts a window, so the
    // headless commands are handled first and never touch the display.
    let argv: Vec<String> = std::env::args().collect();
    if let Some(i) = argv.iter().position(|a| a == "--cli") {
        std::process::exit(cli::run(&argv[i + 1..]));
    }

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
            // Stopped on purpose (igloo --cli stop, or the window's Stop button).
            Err(e) if e == "stopped" => Ok(()),
            Err(e) => {
                eprintln!("Launch failed: {e}");
                std::process::exit(1);
            }
        };
    }

    if std::env::args().any(|a| a == "--help" || a == "-h") {
        print!("{}", cli::HELP);
        return Ok(());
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

    let result = eframe::run_native(
        "Igloo",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    if let Err(e) = &result {
        retry_with_mesa(e);
    }
    result
}

/// OpenGL setup can fail when the GPU driver's user-space libraries do not
/// match the loaded kernel module: a Flatpak whose runtime has no GL extension
/// for the host's NVIDIA version, or a host driver updated but not reloaded.
/// The window then never opens. Restart once with libglvnd pointed at Mesa,
/// which always ships in the runtime and on the host, so the app still comes
/// up (on llvmpipe at worst) instead of exiting with a glutin error.
fn retry_with_mesa(err: &eframe::Error) {
    use std::os::unix::process::CommandExt;
    const MARK: &str = "IGLOO_GL_FALLBACK";
    if std::env::var_os(MARK).is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    eprintln!("OpenGL setup failed ({err}); retrying with the Mesa driver.");
    let failed = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(MARK, "1")
        .env("__GLX_VENDOR_LIBRARY_NAME", "mesa")
        .exec();
    eprintln!("Could not restart with Mesa: {failed}");
}
