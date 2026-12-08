//! Game launch, prefix management, OptiScaler & lsfg-vk preparation, and network isolation.

use crate::jobs::{self, Shared};
use crate::runner::{self, Launch, Runner};
use crate::settings::{Game, Settings};
use crate::system::SystemInfo;
use std::path::PathBuf;
use std::process::Command;

pub fn pick_runner<'a>(
    runners: &'a [Runner],
    game: &Game,
    settings: &Settings,
) -> Result<&'a Runner, String> {
    if let Some(id) = &game.runner {
        if let Some(r) = runners.iter().find(|r| &r.id == id) {
            return Ok(r);
        }
        return Err(format!("Selected runner '{id}' is no longer installed."));
    }
    if !settings.runner.is_empty() {
        if let Some(r) = runners.iter().find(|r| r.id == settings.runner) {
            return Ok(r);
        }
    }
    runners
        .first()
        .ok_or_else(|| "No Proton or Wine installation found. Install Proton via Steam or Wine.".into())
}

/// Does this install ship the Steamworks client libraries (or a `steam_appid.txt`)?
///
/// Those titles call into a running Steam client; everything else starts straight from its own
/// executable. The launcher itself never starts Steam either way.
/// True when the Steam client process is up. Steam writes its client PID to
/// `~/.steam/steam.pid`; a live PID whose command is Steam means games that talk to the
/// client over IPC can start directly. `proc_dir` is injectable ("/proc") for tests.
fn steam_client_alive(pid_path: &std::path::Path, proc_dir: &std::path::Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(pid_path) else {
        return false;
    };
    let pid = raw.trim();
    if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let cmd = proc_dir.join(pid).join("cmdline");
    match std::fs::read(&cmd) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).to_lowercase().contains("steam"),
        Err(_) => false,
    }
}

/// Where Steam's client PID file lives for the current user.
fn home_steam_pid() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| {
        std::path::PathBuf::from(h)
            .join(".steam")
            .join("steam.pid")
    })
}

pub fn ships_steamworks(exe: &std::path::Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    // Games often keep the launcher in `bin/` or `bin64/` with the API one level up.
    let root = match dir.file_name().and_then(|n| n.to_str()) {
        Some(n) if n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("bin64") => {
            dir.parent().unwrap_or(dir)
        }
        _ => dir,
    };
    fn walk(dir: &std::path::Path, depth: u8) -> bool {
        if depth == 0 {
            return false;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains("steam_api") || name.contains("steamclient") {
                return true;
            }
            if name == "steam_appid.txt" {
                return true;
            }
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                // Skip the Proton prefix and download caches; they are not the game.
                if name == "compatdata" || name == "steamapps" || name == "pfx" {
                    continue;
                }
                subdirs.push(entry.path());
            }
        }
        subdirs.iter().any(|p| walk(p, depth - 1))
    }
    walk(root, 4)
}

pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), ch) if ch == q => quote = None,
            (Some(_), ch) => cur.push(ch),
            (None, '"' | '\'') => quote = Some(c),
            (None, '\\') => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            (None, ch) if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (None, ch) => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn effective_lsfg_dll(settings: &Settings) -> Option<PathBuf> {
    let t = settings.lsfg_dll.trim();
    if !t.is_empty() {
        let p = PathBuf::from(t);
        if p.is_file() {
            return Some(p);
        }
    }
    crate::lsfg::find_dll()
}

/// Where a running game records its process group, so `igloo --cli stop` can find
/// it from a different process (and `running` can tell what is alive).
pub fn run_file(id: &str) -> std::path::PathBuf {
    crate::paths::data_root().join("run").join(format!("{id}.pid"))
}

pub fn launch_game(
    job: Shared,
    game: Game,
    settings: Settings,
    sys: SystemInfo,
    runners: Vec<Runner>,
) -> Result<u64, String> {
    // `jobs::run` records the child's process group once it has spawned, but it
    // then blocks until the game exits. Watch for that group from a helper thread
    // so a `stop` from another terminal knows what to signal.
    let file = run_file(&game.id);
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let job = job.clone();
        let cancel = cancel.clone();
        let file = file.clone();
        std::thread::spawn(move || {
            for _ in 0..1200 {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if let Some(pgid) = job.lock().unwrap().pgid {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    if let Some(dir) = file.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = crate::paths::write_atomic(&file, format!("{pgid}").as_bytes());
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        });
    }

    let result = launch_game_inner(job, game, settings, sys, runners);
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_file(&file);
    result
}

fn launch_game_inner(
    job: Shared,
    mut game: Game,
    settings: Settings,
    mut sys: SystemInfo,
    runners: Vec<Runner>,
) -> Result<u64, String> {
    if !game.exe.exists() {
        return Err(format!(
            "Executable not found: {}",
            game.exe.display()
        ));
    }

    let cwd = game.effective_working_dir();
    let prefix = game.effective_prefix(&settings);
    let args = split_args(&game.args);

    jobs::stage(&job, format!("Preparing {}", game.name));

    // 1. OptiScaler deployment / clean removal for Windows DX12/DX11 games.
    if !game.native {
        let game_dir = crate::optiscaler::deploy_dir(&game.exe);
        let src = crate::optiscaler::find_source(&settings.optiscaler_path);
        match crate::optiscaler::sync(
            &game_dir,
            game.perf.optiscaler,
            game.perf.optiscaler_proxy,
            src.as_deref(),
        ) {
            Ok(Some(msg)) => jobs::log(&job, msg),
            Ok(None) => {}
            Err(e) => return Err(e),
        }
    }

    // 32-bit games cannot load the 64-bit lsfg-vk layer or a 64-bit-only MangoHud;
    // without this the launch claimed both and the game showed neither.
    if crate::system::exe_is_32bit(&game.exe) {
        let lsfg32 = crate::lsfg::find().is_some_and(|s| crate::lsfg::runs_in_32bit(&s));
        for note in crate::tune::adapt_32bit(&mut game, &mut sys, lsfg32) {
            jobs::log(&job, note);
        }
    }

    // lsfg-vk only hooks the Windows presentation path; native games cannot use it.
    if game.native && game.perf.lsfg.on {
        game.perf.lsfg.on = false;
        jobs::log(
            &job,
            "Native game: lsfg-vk frame generation is off (it hooks the Windows presentation path).",
        );
    }

    // 2. lsfg-vk preparation if requested.
    let mut lsfg_enable: Vec<(String, String)> = Vec::new();
    let mut lsfg_dll: Option<PathBuf> = None;
    if game.perf.lsfg.on {
        let source = crate::lsfg::find().ok_or_else(|| {
            "lsfg-vk is not installed (checked host Vulkan layers and Flatpak org.freedesktop.Platform.VulkanLayer.lsfgvk).".to_string()
        })?;
        let dll = effective_lsfg_dll(&settings).ok_or_else(|| {
            "Lossless.dll was not found. Install Lossless Scaling on Steam or set its path in Settings.".to_string()
        })?;
        lsfg_enable = crate::lsfg::prepare(
            &source,
            &crate::paths::lsfg_dir(),
            &crate::lsfg::implicit_dir(),
        )
        .map_err(|e| format!("Failed to prepare lsfg-vk layer: {e}"))?;
        lsfg_dll = Some(dll);
        jobs::log(
            &job,
            format!(
                "lsfg-vk active ({}x, flow {:.2}{})",
                game.perf.lsfg.multiplier,
                game.perf.lsfg.flow_scale,
                if game.perf.lsfg.performance {
                    ", performance"
                } else {
                    ""
                }
            ),
        );
    }

    // 3. Build runner command (Proton/Wine vs Native Linux).
    let mut picked_runner: Option<Runner> = None;
    let mut cmd = if game.native {
        // Source-engine style games talk to the Steam client over IPC and cannot start
        // without it (the client was not running, the game dies in SteamAPI_Init). When
        // the client is down, hand the launch to `steam -applaunch`, which boots it.
        let wants_steam = ships_steamworks(&game.exe) && game.steam_appid.is_some();
        let client_up = home_steam_pid()
            .map(|p| steam_client_alive(&p, std::path::Path::new("/proc")))
            .unwrap_or(false);
        if wants_steam && !client_up {
            match crate::runner::which("steam") {
                Some(steam) => {
                    let appid = game.steam_appid.unwrap();
                    jobs::log(
                        &job,
                        format!(
                            "Runner: Steam client (appid {appid}); the client was not running, so Steam is started first"
                        ),
                    );
                    let mut c = Command::new(steam);
                    c.arg("-applaunch").arg(appid.to_string()).args(&args);
                    c
                }
                None => {
                    jobs::log(
                        &job,
                        "Warning: this game needs the Steam client running, and the steam command was not found. Trying the executable directly.".to_string(),
                    );
                    jobs::log(&job, format!("Runner: Native Linux ({})", game.exe.display()));
                    let mut c = Command::new(&game.exe);
                    c.args(&args);
                    c
                }
            }
        } else {
            jobs::log(&job, format!("Runner: Native Linux ({})", game.exe.display()));
            let mut c = Command::new(&game.exe);
            c.args(&args);
            c
        }
    } else {
        let r = pick_runner(&runners, &game, &settings)?.clone();
        // umu only applies its per-game fixes and Epic online handling when it gets
        // an id from its own database plus a real store, so look the game up by
        // title; Steam app ids already map to umu ids one to one.
        let store = if game.source.eq_ignore_ascii_case("Epic") {
            "egs"
        } else {
            "none"
        };
        let umu_gid = game
            .steam_appid
            .map(|id| format!("umu-{id}"))
            .or_else(|| crate::umu_db::lookup(&game.name, store))
            .unwrap_or_else(|| game.id.clone());
        // Epic games launch through legendary (the way Heroic does): legendary
        // resolves the real executable and sets the Epic authentication
        // environment the bootstrap exe needs, with umu-run as its Proton
        // wrapper. A direct umu run of Launcher.exe without that environment
        // dies silently right after container setup.
        let epic_app = game
            .source_key
            .strip_prefix("epic:")
            .filter(|_| game.source.eq_ignore_ascii_case("Epic"))
            .map(str::to_string);
        if let (crate::runner::Method::Umu | crate::runner::Method::Auto, Some(epic_app), Some(umu_path)) = (
            settings.method,
            epic_app,
            runner::umu_run(),
        ) {
            if let Some(bin) = crate::epic::find(&settings.epic_path) {
                let gameid = crate::umu_db::lookup_codename(&epic_app, store)
                    .or_else(|| crate::umu_db::lookup(&game.name, store))
                    .unwrap_or_else(|| "umu-0".to_string());
                let wrapper = umu_path.display().to_string();
                let mut c = crate::epic::launch_cmd(&bin, &epic_app, &wrapper);
                c.env("WINEPREFIX", &prefix)
                    .env("PROTONPATH", &r.path)
                    .env("GAMEID", &gameid)
                    .env("STORE", store);
                // Tells the steam runtime to mount the game's own directory, so
                // installs on other drives are reachable inside the container.
                if let Some(dir) = game.working_dir.as_ref() {
                    c.env("STEAM_COMPAT_INSTALL_PATH", dir);
                }
                jobs::log(
                    &job,
                    format!(
                        "Runner: Epic via legendary (GameID {gameid}, store {store}), Proton through umu-run"
                    ),
                );
                picked_runner = Some(r);
                c
            } else {
                jobs::log(
                    &job,
                    "Warning: legendary was not found for this Epic game; running the executable directly.".to_string(),
                );
                let (c, desc) = runner::command(&Launch {
                    runner: &r,
                    method: settings.method,
                    prefix: &prefix,
                    exe: &game.exe,
                    args: &args,
                    game_id: &umu_gid,
                    store,
                })?;
                jobs::log(&job, format!("Runner: {desc}"));
                picked_runner = Some(r);
                c
            }
        } else {
            let (mut c, desc) = runner::command(&Launch {
                runner: &r,
                method: settings.method,
                prefix: &prefix,
                exe: &game.exe,
                args: &args,
                game_id: &umu_gid,
                store,
            })?;
            if let Some(appid) = game.steam_appid {
                let s = appid.to_string();
                c.env("SteamAppId", &s).env("SteamGameId", &s);
            }
            jobs::log(&job, format!("Runner: {desc}"));
            picked_runner = Some(r);
            c
        }
    };
    cmd.current_dir(&cwd);

    // 4. Apply hardware-tuned + user environment variables.
    let env_vars = crate::tune::build_env(
        &game,
        &sys,
        &settings,
        &lsfg_enable,
        lsfg_dll.as_deref(),
    );
    for (k, v) in &env_vars {
        cmd.env(k, v);
    }
    if let Some(cap) = crate::tune::effective_fps_cap(
        &game.perf,
        settings.effective_hz(&sys),
        settings.vrr,
    ) {
        jobs::log(&job, format!("FPS limit: {cap} fps"));
    }

    // 5. Optional wrappers: gamemoderun & mangohud.
    if crate::tune::uses_mangohud(&game, &sys, &settings) {
        cmd = wrap_mangohud(&cmd);
    }
    if game.perf.gamemode && sys.has_gamemode {
        cmd = wrap_prefix("gamemoderun", &cmd);
    }

    // 6. Per-game internet isolation if toggled on!
    if game.offline {
        let backend = sys.net_backend.ok_or_else(|| {
            "Internet isolation requested, but neither bwrap, firejail, nor unshare is installed.".to_string()
        })?;
        jobs::log(
            &job,
            format!("Network: OFFLINE ({})", backend.label()),
        );
        cmd = crate::net::wrap_offline(&cmd, backend);
    } else {
        jobs::log(&job, "Network: Allowed");
    }

    // Ensure Stop button also tears down wineserver for this prefix.
    if let Some(r) = picked_runner {
        let pfx = prefix.clone();
        job.lock().unwrap().on_stop = Some(Box::new(move || {
            runner::kill_prefix(&r, &pfx);
        }));
    }

    jobs::stage(&job, format!("Running {}", game.name));
    let elapsed = jobs::run(&job, &mut cmd)?;
    Ok(elapsed.as_secs())
}

/// `mangohud --dlsym <cmd>`. Wine and Proton load OpenGL with dlopen, which a plain
/// LD_PRELOAD never hooks, so OpenGL games (Godot, older engines) showed no counter;
/// `--dlsym` also preloads MangoHud's dlsym shim. Vulkan games are unaffected: they still
/// pick up the layer through MANGOHUD=1.
fn wrap_mangohud(cmd: &Command) -> Command {
    wrap_prefix_args("mangohud", &["--dlsym"], cmd)
}

fn wrap_prefix(wrapper: &str, cmd: &Command) -> Command {
    wrap_prefix_args(wrapper, &[], cmd)
}

fn wrap_prefix_args(wrapper: &str, extra: &[&str], cmd: &Command) -> Command {
    let mut wrapped = Command::new(wrapper);
    wrapped.args(extra);
    wrapped.arg(cmd.get_program());
    wrapped.args(cmd.get_args());
    if let Some(d) = cmd.get_current_dir() {
        wrapped.current_dir(d);
    }
    for (k, v) in cmd.get_envs() {
        match v {
            Some(val) => {
                wrapped.env(k, val);
            }
            None => {
                wrapped.env_remove(k);
            }
        }
    }
    wrapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mangohud_wrap_uses_dlsym_and_keeps_env() {
        let mut c = Command::new("legendary");
        c.args(["launch", "app"]).env("GAMEID", "umu-0");
        let w = wrap_mangohud(&c);
        assert_eq!(w.get_program(), "mangohud");
        let args: Vec<_> = w.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        // Without --dlsym the OpenGL hook never fires under Wine (Brotato showed nothing).
        assert_eq!(args, ["--dlsym", "legendary", "launch", "app"]);
        assert!(w.get_envs().any(|(k, v)| k == "GAMEID" && v == Some("umu-0".as_ref())));
    }

    #[test]
    fn split_args_handles_quotes_and_spaces() {
        assert_eq!(
            split_args(r#"-dx12 -name "My Game" -skip"#),
            vec!["-dx12", "-name", "My Game", "-skip"]
        );
    }

    #[test]
    fn spots_steamworks_in_an_install() {
        let root = std::env::temp_dir().join(format!("launcher-steamworks-{}", std::process::id()));
        let bin = root.join("Game").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("game.exe");
        std::fs::write(&exe, b"stub").unwrap();
        // A plain install has nothing Steam-related in it.
        assert!(!ships_steamworks(&exe));
        // The API next to the exe counts, and so does a `steam_appid.txt` one level up.
        std::fs::write(bin.join("steam_api64.dll"), b"stub").unwrap();
        assert!(ships_steamworks(&exe));
        std::fs::remove_file(bin.join("steam_api64.dll")).unwrap();
        std::fs::write(root.join("Game").join("steam_appid.txt"), b"4000").unwrap();
        assert!(ships_steamworks(&exe));
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn steam_client_alive_checks_the_pid_file() {
        let dir = std::env::temp_dir().join(format!("igloo-steam-{}", std::process::id()));
        let fake_proc = dir.join("proc");
        std::fs::create_dir_all(fake_proc.join("1234")).unwrap();
        std::fs::write(fake_proc.join("1234").join("cmdline"), b"/usr/bin/steam\0").unwrap();
        let pid_file = dir.join("steam.pid");
        std::fs::write(&pid_file, b"1234\n").unwrap();
        assert!(steam_client_alive(&pid_file, &fake_proc));

        // A PID with no /proc entry means the client is down.
        std::fs::write(&pid_file, b"999999\n").unwrap();
        assert!(!steam_client_alive(&pid_file, &fake_proc));

        // Garbage or a missing file also read as "not running".
        std::fs::write(&pid_file, b"garbage\n").unwrap();
        assert!(!steam_client_alive(&pid_file, &fake_proc));
        assert!(!steam_client_alive(&dir.join("missing.pid"), &fake_proc));

        let _ = std::fs::remove_dir_all(&dir);
    }

}
