//! Rootless per-game network isolation ("Disable internet").
//!
//! Uses Linux network namespaces with zero root privileges or system firewall changes:
//! - Primary: `bwrap --bind / / --dev-bind /dev /dev --unshare-net` (keeps uid intact and
//!   brings `lo` 127.0.0.1 up for Wine/Proton local IPC, while dropping all external interfaces).
//! - Fallback 1: `firejail --noprofile --net=none`
//! - Fallback 2: `unshare -U -n --map-current-user`

use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetBackend {
    Bwrap,
    Firejail,
    Unshare,
}

impl NetBackend {
    pub fn label(self) -> &'static str {
        match self {
            NetBackend::Bwrap => "bubblewrap (network namespace, lo up)",
            NetBackend::Firejail => "firejail (--net=none)",
            NetBackend::Unshare => "unshare (user + net namespace)",
        }
    }

    #[allow(dead_code)] // kept for diagnostics; the Overview no longer shows the backend short name
    pub fn short(self) -> &'static str {
        match self {
            NetBackend::Bwrap => "bwrap",
            NetBackend::Firejail => "firejail",
            NetBackend::Unshare => "unshare",
        }
    }
}

pub fn detect_backend() -> Option<NetBackend> {
    if crate::runner::which("bwrap").is_some() {
        Some(NetBackend::Bwrap)
    } else if crate::runner::which("firejail").is_some() {
        Some(NetBackend::Firejail)
    } else if crate::runner::which("unshare").is_some() {
        Some(NetBackend::Unshare)
    } else {
        None
    }
}

/// Wraps an existing `Command` (copying its program, args, env, and current_dir) so it runs
/// without external network access.
pub fn wrap_offline(cmd: &Command, backend: NetBackend) -> Command {
    let mut wrapped = match backend {
        NetBackend::Bwrap => {
            let mut c = Command::new("bwrap");
            c.args(["--bind", "/", "/", "--dev-bind", "/dev", "/dev", "--unshare-net", "--"]);
            c
        }
        NetBackend::Firejail => {
            let mut c = Command::new("firejail");
            c.args(["--noprofile", "--net=none", "--quiet", "--"]);
            c
        }
        NetBackend::Unshare => {
            let mut c = Command::new("unshare");
            c.args(["-U", "-n", "--map-current-user", "--"]);
            c
        }
    };
    wrapped.arg(cmd.get_program());
    wrapped.args(cmd.get_args());
    if let Some(dir) = cmd.get_current_dir() {
        wrapped.current_dir(dir);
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
    fn wrap_offline_preserves_program_args_env_and_cwd() {
        let mut orig = Command::new("/usr/bin/umu-run");
        orig.args(["C:\\game.exe", "-dx12"]);
        orig.env("WINEPREFIX", "/tmp/pfx");
        orig.current_dir("/tmp");

        let wrapped = wrap_offline(&orig, NetBackend::Bwrap);
        assert_eq!(wrapped.get_program().to_string_lossy(), "bwrap");
        let args: Vec<String> = wrapped
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"--unshare-net".to_string()));
        assert!(args.ends_with(&[
            "--".into(),
            "/usr/bin/umu-run".into(),
            "C:\\game.exe".into(),
            "-dx12".into()
        ]));
        assert_eq!(
            wrapped.get_current_dir().map(|p| p.to_string_lossy().into_owned()),
            Some("/tmp".to_string())
        );
        assert!(wrapped
            .get_envs()
            .any(|(k, v)| k == "WINEPREFIX" && v == Some(std::ffi::OsStr::new("/tmp/pfx"))));
    }

    #[test]
    fn bwrap_actually_isolates_network_when_installed() {
        let Some(backend) = detect_backend() else {
            return;
        };
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat /proc/net/dev"]);
        let mut isolated = wrap_offline(&cmd, backend);
        let out = isolated.output().expect("run isolated sh");
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        // Only `lo` should exist inside the isolated namespace (no eth0/wlan0/enp*).
        let ifaces: Vec<&str> = text
            .lines()
            .skip(2)
            .filter_map(|l| l.split(':').next().map(str::trim))
            .filter(|n| !n.is_empty())
            .collect();
        assert_eq!(ifaces, vec!["lo"], "expected only loopback, got {ifaces:?}");
    }
}
