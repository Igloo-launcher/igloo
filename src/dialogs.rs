//! Native file/folder pickers via zenity or kdialog, plus xdg-open.

use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Folder,
    File,
    Save,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    AddExe,
    AddNative,
    GamePrefix(String),
    GameDir(String),
    OptiScalerPath,
    LosslessDll,
    PrefixesDir,
    ExportLog(String),
    /// Folder for the Epic download shown in the install dialog.
    EpicBase,
    /// Wine prefix for the Epic game shown in the install dialog.
    EpicPrefix,
    /// Destination chosen while moving an installed Epic game.
    EpicMoveBase,
    /// A Windows installer .exe that runs once in its own prefix, Faugus style.
    AddInstaller,
}

pub fn available() -> bool {
    crate::runner::which("zenity").is_some() || crate::runner::which("kdialog").is_some()
}

pub fn pick(
    kind: PickKind,
    title: &str,
    filter: Option<(&str, &[&str])>,
    start: Option<&str>,
) -> Option<PathBuf> {
    let mut c = if crate::runner::which("zenity").is_some() {
        let mut c = Command::new("zenity");
        c.arg("--file-selection").arg(format!("--title={title}"));
        match kind {
            PickKind::Folder => {
                c.arg("--directory");
            }
            PickKind::Save => {
                c.args(["--save", "--confirm-overwrite"]);
            }
            PickKind::File => {}
        }
        if let Some((name, exts)) = filter {
            let globs: Vec<String> = exts
                .iter()
                .map(|e| format!("*.{e} *.{}", e.to_uppercase()))
                .collect();
            c.arg(format!("--file-filter={name} | {}", globs.join(" ")));
        }
        if let Some(s) = start.filter(|s| !s.is_empty()) {
            c.arg(format!("--filename={s}"));
        }
        c
    } else if crate::runner::which("kdialog").is_some() {
        let mut c = Command::new("kdialog");
        c.arg("--title").arg(title);
        let start = start
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| crate::paths::home().display().to_string());
        match kind {
            PickKind::Folder => c.arg("--getexistingdirectory").arg(start),
            PickKind::File => c.arg("--getopenfilename").arg(start),
            PickKind::Save => c.arg("--getsavefilename").arg(start),
        };
        if let Some((name, exts)) = filter {
            if kind != PickKind::Folder {
                let globs: Vec<String> = exts.iter().map(|e| format!("*.{e}")).collect();
                c.arg(format!("{} ({name})", globs.join(" ")));
            }
        }
        c
    } else {
        return None;
    };
    crate::paths::restore_input_method(&mut c);
    let output = c.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

pub fn open(target: &str) -> Result<(), String> {
    let mut c = Command::new("xdg-open");
    crate::paths::restore_input_method(&mut c);
    c.arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {target}: {e}"))
}
