//! Headless command line mode: `igloo --cli <command> [options]`.
//!
//! Nothing here starts egui, so every command works over SSH, from a script or
//! from a cron job. `play` goes through the same `ops::launch_game` pipeline as
//! the GUI, so hardware tuning, internet isolation and the Proton runner
//! behave exactly as they do in the window.

use crate::settings::{Game, Library, Settings};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const HELP: &str = "\
Igloo, without the window.

Usage: igloo --cli <command> [options]

  list [--json]                Games in the library
  search <text>                Games whose name contains <text>
  info <game> [--json]         Everything the launcher knows about one game
  play <game> [--detach]       Start a game (tuning, isolation and runner applied)
  stop <game>                  Stop a game started from here
  running                      Games started from here that are still running
  tune <game> | --all          Apply the hardware-aware tuning and save it
  import [source] [--dry-run]  Import from steam, heroic, lutris, faugus or all
  stores [--json]              Your Epic library, when legendary is signed in
  downloads                    Completed downloads and the queue
  shortcut list                Per-game start menu entries
  shortcut add|remove <game>   Add or remove one

<game> is an id from `list`, a full name, or any unique part of a name.
`play` prints the game's output and waits; `--detach` returns at once.
";

/// Entry point. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    // Rust ignores SIGPIPE, so writing into a closed pipe (`igloo --cli list | head`)
    // turns into a panic. A command line tool should just stop quietly instead.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };

    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    let rest = if args.is_empty() { args } else { &args[1..] };
    let result = match cmd {
        "" | "help" | "-h" | "--help" => {
            print!("{HELP}");
            return 0;
        }
        "list" => cmd_list(rest),
        "search" => cmd_search(rest),
        "info" => cmd_info(rest),
        "play" | "launch" => cmd_play(rest),
        "stop" => cmd_stop(rest),
        "running" | "status" => {
            cmd_running();
            Ok(())
        }
        "tune" => cmd_tune(rest),
        "import" => cmd_import(rest),
        "shortcut" | "shortcuts" => cmd_shortcut(rest),
        "stores" | "epic" => cmd_stores(rest),
        "downloads" => cmd_downloads(),
        other => Err(format!("Unknown command \"{other}\". Try `igloo --cli help`.")),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

// ---------- helpers ----------

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// Everything that is not a `--flag`.
fn words(args: &[String]) -> Vec<&str> {
    args.iter()
        .filter(|a| !a.starts_with("--"))
        .map(|a| a.as_str())
        .collect()
}

fn resolve(lib: &Library, needle: &str) -> Result<usize, String> {
    let want = needle.trim();
    if let Some(i) = lib.games.iter().position(|g| g.id == want) {
        return Ok(i);
    }
    let low = want.to_lowercase();
    if let Some(i) = lib.games.iter().position(|g| g.name.to_lowercase() == low) {
        return Ok(i);
    }
    let hits: Vec<usize> = lib
        .games
        .iter()
        .enumerate()
        .filter(|(_, g)| g.name.to_lowercase().contains(&low))
        .map(|(i, _)| i)
        .collect();
    match hits.len() {
        0 => Err(format!("No game matches \"{want}\". `igloo --cli list` shows them all.")),
        1 => Ok(hits[0]),
        _ => {
            let mut named: Vec<(&str, &str)> = hits
                .iter()
                .map(|i| (lib.games[*i].name.as_str(), lib.games[*i].id.as_str()))
                .collect();
            named.sort_by_key(|(name, _)| name.to_lowercase());
            let mut msg = format!("\"{want}\" matches {} games:\n", hits.len());
            for (name, id) in named {
                msg.push_str(&format!("  {:<24} {}\n", id, name));
            }
            Err(msg.trim_end().to_string())
        }
    }
}

fn table(header: &[&str], rows: Vec<Vec<String>>) {
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            let w = cell.chars().count();
            if i < widths.len() && w > widths[i] {
                widths[i] = w;
            }
        }
    }
    let mut line = String::new();
    for (i, h) in header.iter().enumerate() {
        if i + 1 == header.len() {
            line.push_str(h);
        } else {
            line.push_str(&format!("{:<width$}  ", h, width = widths[i]));
        }
    }
    println!("{line}");
    for row in rows {
        let mut line = String::new();
        for (i, cell) in row.iter().enumerate() {
            if i + 1 == row.len() {
                line.push_str(cell);
            } else {
                line.push_str(&format!("{:<width$}  ", cell, width = widths[i]));
            }
        }
        println!("{line}");
    }
}

fn playtime(secs: u64) -> String {
    if secs < 60 {
        return format!("{secs}s");
    }
    let m = secs / 60;
    if m < 60 {
        return format!("{m}m");
    }
    format!("{}h {}m", m / 60, m % 60)
}

fn kind(g: &Game) -> &'static str {
    if g.native {
        "linux"
    } else {
        "proton"
    }
}

// ---------- commands ----------

fn cmd_list(args: &[String]) -> Result<(), String> {
    let lib = Library::load();
    if lib.games.is_empty() {
        println!("The library is empty. Add a game in the window, or run `igloo --cli import`.");
        return Ok(());
    }
    let mut games: Vec<&Game> = lib.games.iter().collect();
    games.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    if flag(args, "--json") {
        let items: Vec<serde_json::Value> = games
            .iter()
            .map(|g| {
                serde_json::json!({
                    "id": g.id,
                    "name": g.name,
                    "exe": g.exe,
                    "native": g.native,
                    "source": g.source,
                    "offline": g.offline,
                    "pinned": g.pinned,
                    "steam_appid": g.steam_appid,
                    "playtime_secs": g.total_secs,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let rows = games
        .iter()
        .map(|g| {
            let mut marks = Vec::new();
            if g.offline {
                marks.push("offline");
            }
            if g.pinned {
                marks.push("pinned");
            }
            if !g.exe.exists() {
                marks.push("missing");
            }
            vec![
                g.id.clone(),
                g.name.clone(),
                if g.source.is_empty() { "-".into() } else { g.source.clone() },
                kind(g).into(),
                marks.join(","),
                playtime(g.total_secs),
            ]
        })
        .collect();
    table(&["ID", "NAME", "SOURCE", "TYPE", "FLAGS", "PLAYED"], rows);
    println!("\n{} game(s).", games.len());
    Ok(())
}

fn cmd_search(args: &[String]) -> Result<(), String> {
    let text = words(args).first().copied().unwrap_or("").to_lowercase();
    if text.is_empty() {
        return Err("Usage: igloo --cli search <text>".into());
    }
    let lib = Library::load();
    let rows: Vec<Vec<String>> = lib
        .games
        .iter()
        .filter(|g| g.name.to_lowercase().contains(&text))
        .map(|g| {
            vec![
                g.id.clone(),
                g.name.clone(),
                g.source.clone(),
                kind(g).into(),
            ]
        })
        .collect();
    if rows.is_empty() {
        println!("Nothing matches \"{text}\".");
        return Ok(());
    }
    table(&["ID", "NAME", "SOURCE", "TYPE"], rows);
    Ok(())
}

fn cmd_info(args: &[String]) -> Result<(), String> {
    let needle = words(args).first().copied().unwrap_or("").to_string();
    if needle.is_empty() {
        return Err("Usage: igloo --cli info <game>".into());
    }
    let lib = Library::load();
    let g = lib.games[resolve(&lib, &needle)?].clone();

    if flag(args, "--json") {
        let value = serde_json::json!({
            "id": g.id,
            "name": g.name,
            "exe": g.exe,
            "exe_exists": g.exe.exists(),
            "native": g.native,
            "source": g.source,
            "source_key": g.source_key,
            "prefix": g.prefix,
            "args": g.args,
            "offline": g.offline,
            "pinned": g.pinned,
            "steam_appid": g.steam_appid,
            "playtime_secs": g.total_secs,
            "log": crate::paths::logs_dir().join(format!("{}.log", g.id)),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    println!("{}", g.name);
    println!("  id         {}", g.id);
    println!("  source     {}", if g.source.is_empty() { "-" } else { &g.source });
    println!("  type       {}", kind(&g));
    println!(
        "  exe        {}{}",
        g.exe.display(),
        if g.exe.exists() { "" } else { "  (missing!)" }
    );
    if let Some(p) = &g.prefix {
        println!("  prefix     {}", p.display());
    }
    if !g.args.trim().is_empty() {
        println!("  args       {}", g.args.trim());
    }
    if let Some(a) = g.steam_appid {
        println!("  steam id   {a}");
    }
    println!("  isolation  {}", if g.offline { "offline (no network)" } else { "network allowed" });
    println!("  played     {}", playtime(g.total_secs));
    println!("  log        {}", crate::paths::logs_dir().join(format!("{}.log", g.id)).display());
    if let Some(pid) = read_pid(&crate::ops::run_file(&g.id)) {
        if unsafe { libc::kill(pid, 0) } == 0 {
            println!("  running    pid {pid}");
        }
    }
    Ok(())
}

fn cmd_play(args: &[String]) -> Result<(), String> {
    let owned: Vec<String> = args.to_vec();
    let needle = words(&owned).first().copied().unwrap_or("").to_string();
    if needle.is_empty() {
        return Err("Usage: igloo --cli play <game> [--detach]".into());
    }
    // Anything after a bare `--` is passed to the game.
    let extra: Vec<String> = match owned.iter().position(|a| a == "--") {
        Some(i) => owned[i + 1..].to_vec(),
        None => Vec::new(),
    };

    let lib = Library::load();
    let mut game = lib.games[resolve(&lib, &needle)?].clone();
    if !extra.is_empty() {
        let joined = extra.join(" ");
        game.args = if game.args.trim().is_empty() {
            joined
        } else {
            format!("{} {}", game.args.trim(), joined)
        };
    }

    let log_path = crate::paths::logs_dir().join(format!("{}.log", game.id));

    if flag(&owned, "--detach") {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find myself: {e}"))?;
        // On a fresh install nothing has created the logs folder yet.
        let _ = std::fs::create_dir_all(crate::paths::logs_dir());
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("cannot open {}: {e}", log_path.display()))?;
        let child = std::process::Command::new(exe)
            .arg("--launch")
            .arg(&game.id)
            .stdin(std::process::Stdio::null())
            .stdout(out.try_clone().map_err(|e| e.to_string())?)
            .stderr(out)
            .spawn()
            .map_err(|e| format!("could not start the game: {e}"))?;
        println!("Started {} (process {}).", game.name, child.id());
        println!("Log: {}", log_path.display());
        return Ok(());
    }

    let settings = Settings::load();
    let sys = crate::system::SystemInfo::detect();
    let runners = crate::runner::discover();
    let job = crate::jobs::Job::new(None);
    let done = Arc::new(AtomicBool::new(false));

    let viewer = {
        let job = job.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            let mut seen = 0usize;
            loop {
                let (batch, total) = {
                    let j = job.lock().unwrap();
                    let total = j.log.len();
                    let batch: Vec<String> = if total > seen {
                        j.log[seen..].to_vec()
                    } else {
                        Vec::new()
                    };
                    (batch, total)
                };
                for line in &batch {
                    println!("{line}");
                }
                seen += batch.len();
                if done.load(Ordering::Relaxed) && seen >= total {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        })
    };

    println!("Starting {} ...", game.name);
    let res = crate::ops::launch_game(job.clone(), game.clone(), settings, sys, runners);
    done.store(true, Ordering::Relaxed);
    let _ = viewer.join();
    crate::jobs::finish(
        &job,
        res.as_ref().map(|_| ()).map_err(|e| e.clone()),
        Some(log_path.clone()),
    );

    match res {
        Ok(_) => {
            println!("\n{} exited. Log: {}", game.name, log_path.display());
            Ok(())
        }
        // A SIGTERM to the game's process group is what `stop` does, so report it
        // as a stop rather than as a crash.
        Err(e) if e.contains("signal: 15") => {
            println!("\n{} was stopped.", game.name);
            Ok(())
        }
        Err(e) => Err(format!("{} failed: {e}\nLog: {}", game.name, log_path.display())),
    }
}

fn cmd_stop(args: &[String]) -> Result<(), String> {
    let needle = words(args).first().copied().unwrap_or("").to_string();
    if needle.is_empty() {
        return Err("Usage: igloo --cli stop <game>".into());
    }
    let lib = Library::load();
    let id = lib.games[resolve(&lib, &needle)?].id.clone();
    let file = crate::ops::run_file(&id);
    let pid = read_pid(&file).ok_or_else(|| format!("{} is not running.", id))?;

    unsafe { libc::kill(-pid, libc::SIGTERM) };
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if unsafe { libc::kill(-pid, 0) } != 0 {
            break;
        }
    }
    unsafe { libc::kill(-pid, libc::SIGKILL) };
    let _ = std::fs::remove_file(&file);
    println!("Stopped {id}.");
    Ok(())
}

fn cmd_running() {
    let dir = crate::paths::data_root().join("run");
    let mut rows: Vec<Vec<String>> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("pid") {
                continue;
            }
            let id = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            match read_pid(&path) {
                Some(pid) if unsafe { libc::kill(pid, 0) } == 0 => {
                    rows.push(vec![id, pid.to_string()])
                }
                _ => {
                    // The game exited without cleaning up; drop the stale file.
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
    if rows.is_empty() {
        println!("Nothing running.");
        return;
    }
    rows.sort();
    table(&["ID", "PID"], rows);
}

fn cmd_tune(args: &[String]) -> Result<(), String> {
    let settings = Settings::load();
    let sys = crate::system::SystemInfo::detect();
    let mut lib = Library::load();

    if flag(args, "--all") {
        for game in &mut lib.games {
            crate::tune::apply_recommended(game, &sys, &settings);
        }
        lib.save();
        println!("Applied the hardware-aware tuning to {} game(s).", lib.games.len());
        return Ok(());
    }

    let needle = words(args).first().copied().unwrap_or("").to_string();
    if needle.is_empty() {
        return Err("Usage: igloo --cli tune <game> | --all".into());
    }
    let i = resolve(&lib, &needle)?;
    crate::tune::apply_recommended(&mut lib.games[i], &sys, &settings);
    lib.save();
    println!("Tuned {}.", lib.games[i].name);
    Ok(())
}

fn cmd_import(args: &[String]) -> Result<(), String> {
    let dry = flag(args, "--dry-run");
    let which = words(args).first().copied().unwrap_or("all").to_lowercase();
    let items = match which.as_str() {
        "all" => crate::importer::discover_all(),
        "steam" => crate::importer::Source::Steam.discover(),
        "heroic" => crate::importer::Source::Heroic.discover(),
        "lutris" => crate::importer::Source::Lutris.discover(),
        "faugus" => crate::importer::Source::Faugus.discover(),
        other => {
            return Err(format!(
                "Unknown source \"{other}\". Use steam, heroic, lutris, faugus or all."
            ))
        }
    };

    let settings = Settings::load();
    let sys = crate::system::SystemInfo::detect();
    let mut lib = Library::load();
    let mut added: Vec<String> = Vec::new();

    for item in items {
        if lib.ignored_sources.contains(&item.source_key) {
            continue;
        }
        let exists = lib.games.iter().any(|g| {
            (!g.source_key.is_empty() && g.source_key == item.source_key)
                || (!item.exe.as_os_str().is_empty() && g.exe == item.exe)
        });
        if exists {
            continue;
        }
        let id = lib.unique_id(&item.name);
        let mut game = Game {
            id,
            name: item.name,
            exe: item.exe,
            native: item.native,
            prefix: item.prefix,
            args: item.args,
            source: item.source,
            source_key: item.source_key,
            steam_appid: item.steam_appid,
            ..Game::default()
        };
        if settings.auto_tune_on_add {
            crate::tune::apply_recommended(&mut game, &sys, &settings);
        }
        added.push(game.name.clone());
        lib.games.push(game);
    }

    if added.is_empty() {
        println!("No new games found from {which}.");
        return Ok(());
    }
    for name in &added {
        println!("{}{}", if dry { "(would add) " } else { "+ " }, name);
    }
    if dry {
        println!("\nDry run: {} game(s) would be added.", added.len());
    } else {
        lib.save();
        println!("\nImported {} game(s) from {which}.", added.len());
    }
    Ok(())
}

fn cmd_shortcut(args: &[String]) -> Result<(), String> {
    let action = words(args).first().copied().unwrap_or("list");
    let lib = Library::load();
    match action {
        "list" => {
            let rows: Vec<Vec<String>> = lib
                .games
                .iter()
                .filter(|g| crate::desktop::game_shortcut_exists(&g.id))
                .map(|g| {
                    vec![
                        g.id.clone(),
                        g.name.clone(),
                        crate::desktop::game_desktop_file(&g.id).display().to_string(),
                    ]
                })
                .collect();
            if rows.is_empty() {
                println!("No per-game start menu entries.");
                return Ok(());
            }
            table(&["ID", "NAME", "FILE"], rows);
            Ok(())
        }
        "add" => {
            let needle = words(args).get(1).copied().unwrap_or("");
            if needle.is_empty() {
                return Err("Usage: igloo --cli shortcut add <game>".into());
            }
            let g = lib.games[resolve(&lib, needle)?].clone();
            crate::desktop::install_game_shortcut(&g.name, &g.id)?;
            println!("Added a start menu entry for {}.", g.name);
            println!("  {}", crate::desktop::game_desktop_file(&g.id).display());
            Ok(())
        }
        "remove" => {
            let needle = words(args).get(1).copied().unwrap_or("");
            if needle.is_empty() {
                return Err("Usage: igloo --cli shortcut remove <game>".into());
            }
            let g = lib.games[resolve(&lib, needle)?].clone();
            if !crate::desktop::game_shortcut_exists(&g.id) {
                println!("{} has no start menu entry.", g.name);
                return Ok(());
            }
            crate::desktop::remove_game_shortcut(&g.id)?;
            println!("Removed the start menu entry for {}.", g.name);
            Ok(())
        }
        other => Err(format!(
            "Unknown shortcut action \"{other}\". Use list, add or remove."
        )),
    }
}

fn cmd_stores(args: &[String]) -> Result<(), String> {
    let Some(bin) = crate::epic::find("") else {
        println!("legendary was not found, so the Epic store is not available.");
        println!("Install it with: pipx install legendary-gl");
        return Ok(());
    };
    if !crate::epic::logged_in() {
        println!("Not signed in to Epic. Sign in from the window, or run: legendary auth");
        return Ok(());
    }
    let games = crate::epic::owned_games(&bin)?;
    let installed: Vec<String> = crate::epic::installed_info(&bin)
        .into_iter()
        .map(|g| g.title)
        .collect();

    if flag(args, "--json") {
        let items: Vec<serde_json::Value> = games
            .iter()
            .map(|g| {
                serde_json::json!({
                    "title": g.title,
                    "app_name": g.app_name,
                    "developer": g.developer,
                    "installed": installed.iter().any(|t| t == &g.title),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let mut rows: Vec<Vec<String>> = games
        .iter()
        .map(|g| {
            vec![
                g.title.clone(),
                g.developer.clone(),
                if installed.iter().any(|t| t == &g.title) { "installed" } else { "" }.to_string(),
            ]
        })
        .collect();
    rows.sort();
    let count = rows.len();
    table(&["TITLE", "DEVELOPER", "STATE"], rows);
    println!("\n{count} game(s) on Epic.");
    Ok(())
}

fn cmd_downloads() -> Result<(), String> {
    let lib = Library::load();
    if lib.downloads.is_empty() && lib.queue.is_empty() {
        println!("No downloads yet.");
        return Ok(());
    }
    if !lib.queue.is_empty() {
        let rows: Vec<Vec<String>> = lib
            .queue
            .iter()
            .map(|d| {
                vec![
                    d.title.clone(),
                    d.store.clone(),
                    d.kind.clone(),
                    crate::paths::human_bytes(d.size),
                ]
            })
            .collect();
        println!("Queue");
        table(&["TITLE", "STORE", "KIND", "SIZE"], rows);
        println!();
    }
    if !lib.downloads.is_empty() {
        let rows: Vec<Vec<String>> = lib
            .downloads
            .iter()
            .map(|d| {
                vec![
                    d.title.clone(),
                    d.store.clone(),
                    d.kind.clone(),
                    crate::paths::human_bytes(d.size),
                    if d.finished > 0 { "finished" } else { "incomplete" }.to_string(),
                ]
            })
            .collect();
        println!("Completed");
        table(&["TITLE", "STORE", "KIND", "SIZE", "STATE"], rows);
    }
    Ok(())
}

// ---------- small file helpers ----------

fn read_pid(path: &std::path::Path) -> Option<i32> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|p| *p > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: &str, name: &str) -> Game {
        Game {
            id: id.into(),
            name: name.into(),
            ..Game::default()
        }
    }

    fn lib_with(games: Vec<Game>) -> Library {
        Library {
            games,
            ..Library::default()
        }
    }

    #[test]
    fn resolves_by_id_then_exact_name_then_part() {
        let lib = lib_with(vec![
            game("elden-ring", "ELDEN RING"),
            game("hollow-knight", "Hollow Knight"),
            game("hollow-2", "Hollow Knight: Silksong"),
        ]);
        assert_eq!(resolve(&lib, "elden-ring").unwrap(), 0);
        assert_eq!(resolve(&lib, "elden ring").unwrap(), 0);
        assert_eq!(resolve(&lib, "silksong").unwrap(), 2);
    }

    #[test]
    fn ambiguous_names_list_the_candidates() {
        let lib = lib_with(vec![
            game("hollow-knight", "Hollow Knight"),
            game("hollow-2", "Hollow Knight: Silksong"),
        ]);
        let err = resolve(&lib, "hollow").unwrap_err();
        assert!(err.contains("matches 2 games"), "{err}");
        assert!(err.contains("hollow-knight"), "{err}");
    }

    #[test]
    fn unknown_names_do_not_resolve_to_something_else() {
        let lib = lib_with(vec![game("a", "Alpha")]);
        assert!(resolve(&lib, "zulu").is_err());
    }

    #[test]
    fn playtime_is_human_readable() {
        assert_eq!(playtime(30), "30s");
        assert_eq!(playtime(90), "1m");
        assert_eq!(playtime(3660), "1h 1m");
    }
}
