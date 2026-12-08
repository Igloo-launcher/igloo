//! Background game processes and live log capture. Runs in its own process group so Stop
//! cleanly tears down the entire Proton/Wine/bwrap tree.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type Shared = Arc<Mutex<Job>>;

const MAX_LINES: usize = 6000;

#[allow(dead_code)]
pub struct Job {
    pub stage: String,
    pub log: Vec<String>,
    pub omitted: usize,
    pub running: bool,
    pub failed: Option<String>,
    pub stopped: bool,
    pub pgid: Option<i32>,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub on_stop: Option<Box<dyn Fn() + Send>>,
    pub repaint: Option<eframe::egui::Context>,
}

impl Job {
    pub fn new(repaint: Option<eframe::egui::Context>) -> Shared {
        Arc::new(Mutex::new(Job {
            stage: "Starting".into(),
            log: Vec::new(),
            omitted: 0,
            running: true,
            failed: None,
            stopped: false,
            pgid: None,
            started: Instant::now(),
            finished: None,
            on_stop: None,
            repaint,
        }))
    }

    pub fn push(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > MAX_LINES {
            let cut = MAX_LINES / 4;
            self.log.drain(..cut);
            self.omitted += cut;
        }
    }

    fn poke(&self) {
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}

pub fn log(job: &Shared, line: impl Into<String>) {
    let mut j = job.lock().unwrap();
    j.push(line);
    j.poke();
}

pub fn stage(job: &Shared, s: impl Into<String>) {
    let s = s.into();
    let mut j = job.lock().unwrap();
    j.push(format!("== {s}"));
    j.stage = s;
    j.poke();
}

pub fn stopped(job: &Shared) -> bool {
    job.lock().unwrap().stopped
}

pub fn stop(job: &Shared) {
    let (pgid, cleanup) = {
        let mut j = job.lock().unwrap();
        j.stopped = true;
        j.push("Stop requested.");
        (j.pgid, j.on_stop.take())
    };
    std::thread::spawn(move || {
        if let Some(pg) = pgid {
            unsafe { libc::kill(-pg, libc::SIGTERM) };
            for _ in 0..80 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if unsafe { libc::kill(-pg, 0) } != 0 {
                    break;
                }
            }
            unsafe { libc::kill(-pg, libc::SIGKILL) };
        }
        if let Some(f) = cleanup {
            f();
        }
    });
}

pub fn run(job: &Shared, c: &mut Command) -> Result<std::time::Duration, String> {
    if stopped(job) {
        return Err("stopped".into());
    }
    let shown = describe(c);
    log(job, format!("$ {}", crate::paths::scrub(&shown)));
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c.process_group(0);
    crate::paths::restore_input_method(c);
    let started = Instant::now();
    let mut child = c
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", c.get_program().to_string_lossy()))?;
    job.lock().unwrap().pgid = Some(child.id() as i32);
    let pipes: Vec<Box<dyn std::io::Read + Send>> = [
        child
            .stdout
            .take()
            .map(|o| Box::new(o) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|e| Box::new(e) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    let readers: Vec<_> = pipes
        .into_iter()
        .map(|pipe| {
            let job = job.clone();
            std::thread::spawn(move || {
                for bytes in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(bytes.strip_suffix(b"\r").unwrap_or(&bytes))
                        .into_owned();
                    let mut j = job.lock().unwrap();
                    j.push(line);
                    j.poke();
                }
            })
        })
        .collect();
    let status = child.wait().map_err(|e| e.to_string());
    for r in readers {
        let _ = r.join();
    }
    let ran = started.elapsed();
    job.lock().unwrap().pgid = None;
    let status = status?;
    // `igloo --cli stop` (another process) ends the group with SIGTERM, then SIGKILL.
    // That is a stop, not a crash, so the log should not call it a failure.
    {
        use std::os::unix::process::ExitStatusExt;
        if matches!(status.signal(), Some(libc::SIGTERM) | Some(libc::SIGKILL)) {
            job.lock().unwrap().stopped = true;
        }
    }
    if stopped(job) {
        return Err("stopped".into());
    }
    if status.success() {
        Ok(ran)
    } else {
        Err(format!(
            "{} ended with {status}",
            c.get_program().to_string_lossy()
        ))
    }
}

pub fn describe(c: &Command) -> String {
    let mut parts = vec![c.get_program().to_string_lossy().into_owned()];
    parts.extend(c.get_args().map(|a| {
        let a = a.to_string_lossy();
        if a.contains(' ') || a.is_empty() {
            format!("'{a}'")
        } else {
            a.into_owned()
        }
    }));
    parts.join(" ")
}

pub fn finish(job: &Shared, result: Result<(), String>, log_file: Option<std::path::PathBuf>) {
    let mut j = job.lock().unwrap();
    match result {
        Ok(()) => {
            j.stage = "Finished".into();
            j.push("== Finished");
        }
        Err(e) if j.stopped => {
            j.stage = "Stopped".into();
            j.push(format!("== Stopped ({e})"));
        }
        Err(e) => {
            j.stage = "Failed".into();
            j.push(format!("== Failed: {e}"));
            j.failed = Some(e);
        }
    }
    j.running = false;
    j.finished = Some(Instant::now());
    if let Some(path) = log_file {
        let header = format!("# Session at {} s since 1970\n", crate::paths::now_secs());
        let tail: Vec<&str> = j.log.iter().rev().take(2000).rev().map(String::as_str).collect();
        let text = crate::paths::scrub(&(header + &tail.join("\n")));
        let _ = crate::paths::write_atomic(&path, text.as_bytes());
    }
    j.poke();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_captured_and_stop_kills_group() {
        let job = Job::new(None);
        run(&job, Command::new("sh").args(["-c", "echo hello; echo err >&2"])).unwrap();
        let log = job.lock().unwrap().log.clone();
        assert!(log.iter().any(|l| l == "hello"));
        assert!(log.iter().any(|l| l == "err"));

        let j2 = Job::new(None);
        let j3 = j2.clone();
        let t = std::thread::spawn(move || {
            run(&j3, Command::new("sh").args(["-c", "sleep 20 & sleep 20; wait"]))
        });
        for _ in 0..50 {
            if j2.lock().unwrap().pgid.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        stop(&j2);
        let r = t.join().unwrap();
        assert_eq!(r, Err("stopped".into()));
    }
}
