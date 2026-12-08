//! External tools some features need, and how to install them on the host. Every
//! feature that depends on one shows the same "missing, install it?" line instead of
//! a switch that silently does nothing.

/// The host package managers Igloo knows how to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Apt,
    Dnf,
    Pacman,
    Zypper,
}

impl Manager {
    /// The first package manager found. `has` says whether a binary exists; it is a
    /// parameter so the choice can be tested without the real system.
    pub fn detect(has: impl Fn(&str) -> bool) -> Option<Manager> {
        [
            ("apt-get", Manager::Apt),
            ("dnf", Manager::Dnf),
            ("pacman", Manager::Pacman),
            ("zypper", Manager::Zypper),
        ]
        .into_iter()
        .find(|(bin, _)| has(bin))
        .map(|(_, m)| m)
    }

    fn install_args(self) -> &'static [&'static str] {
        match self {
            Manager::Apt => &["apt-get", "install", "-y"],
            Manager::Dnf => &["dnf", "install", "-y"],
            Manager::Pacman => &["pacman", "-S", "--noconfirm", "--needed"],
            Manager::Zypper => &["zypper", "--non-interactive", "install"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dep {
    MangoHud,
    /// MangoHud's 32-bit library, for 32-bit games.
    MangoHud32,
    GameMode,
    Bubblewrap,
    Umu,
    Zenity,
    Ffmpeg,
    Curl,
    Tar,
    SevenZip,
}

impl Dep {
    /// The binary whose presence in PATH means the tool is installed.
    pub fn bin(self) -> &'static str {
        match self {
            Dep::MangoHud => "mangohud",
            Dep::MangoHud32 => "mangohud",
            Dep::GameMode => "gamemoderun",
            Dep::Bubblewrap => "bwrap",
            Dep::Umu => "umu-run",
            Dep::Zenity => "zenity",
            Dep::Ffmpeg => "ffmpeg",
            Dep::Curl => "curl",
            Dep::Tar => "tar",
            Dep::SevenZip => "7z",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Dep::MangoHud => "MangoHud",
            Dep::MangoHud32 => "32-bit MangoHud",
            Dep::GameMode => "GameMode",
            Dep::Bubblewrap => "Bubblewrap",
            Dep::Umu => "umu-launcher",
            Dep::Zenity => "Zenity",
            Dep::Ffmpeg => "FFmpeg",
            Dep::Curl => "curl",
            Dep::Tar => "tar",
            Dep::SevenZip => "7-Zip",
        }
    }

    /// What stops working without it, finishing the sentence "X is not installed, so ...".
    pub fn needed_for(self) -> &'static str {
        match self {
            Dep::MangoHud => "the FPS counter cannot be shown",
            Dep::MangoHud32 => "MangoHud cannot hook this 32-bit game",
            Dep::GameMode => "GameMode cannot be switched on",
            Dep::Bubblewrap => "the internet block cannot work (firejail or unshare would also do)",
            Dep::Umu => "Proton games start without umu's runtime and game fixes",
            Dep::Zenity => "Browse… buttons cannot open a file picker",
            Dep::Ffmpeg => "cover art and banners cannot be downloaded",
            Dep::Curl => "downloads, cover art and ratings do not work",
            Dep::Tar => "Proton releases cannot be unpacked",
            Dep::SevenZip => "OptiScaler cannot be downloaded (it ships as a .7z)",
        }
    }

    /// The package that provides it, or `None` when the distro does not ship one.
    pub fn package(self, m: Manager) -> Option<&'static str> {
        Some(match (self, m) {
            (Dep::MangoHud, _) => "mangohud",
            // Debian and Ubuntu do not package the i386 build.
            (Dep::MangoHud32, Manager::Apt) => return None,
            (Dep::MangoHud32, Manager::Dnf) => "mangohud.i686",
            (Dep::MangoHud32, Manager::Pacman) => "lib32-mangohud",
            (Dep::MangoHud32, Manager::Zypper) => "mangohud-32bit",
            (Dep::GameMode, _) => "gamemode",
            (Dep::Bubblewrap, _) => "bubblewrap",
            (Dep::Umu, Manager::Dnf | Manager::Pacman) => "umu-launcher",
            (Dep::Umu, _) => return None,
            (Dep::Zenity, _) => "zenity",
            // Fedora's own build; the full one lives in RPM Fusion.
            (Dep::Ffmpeg, Manager::Dnf) => "ffmpeg-free",
            (Dep::Ffmpeg, _) => "ffmpeg",
            (Dep::Curl, _) => "curl",
            (Dep::Tar, _) => "tar",
            (Dep::SevenZip, Manager::Apt) => "p7zip-full",
            (Dep::SevenZip, Manager::Dnf) => "p7zip-plugins",
            (Dep::SevenZip, _) => "7zip",
        })
    }

    /// Where to get it by hand when no package is available.
    pub fn homepage(self) -> &'static str {
        match self {
            Dep::MangoHud | Dep::MangoHud32 => "https://github.com/flightlessmango/MangoHud",
            Dep::GameMode => "https://github.com/FeralInteractive/gamemode",
            Dep::Bubblewrap => "https://github.com/containers/bubblewrap",
            Dep::Umu => "https://github.com/Open-Wine-Components/umu-launcher/releases",
            Dep::Zenity => "https://gitlab.gnome.org/GNOME/zenity",
            Dep::Ffmpeg => "https://ffmpeg.org/download.html",
            Dep::Curl => "https://curl.se",
            Dep::Tar => "https://www.gnu.org/software/tar",
            Dep::SevenZip => "https://www.7-zip.org",
        }
    }

    pub fn present(self) -> bool {
        match self {
            Dep::Umu => crate::runner::umu_run().is_some(),
            Dep::SevenZip => seven_zip().is_some(),
            Dep::MangoHud32 => crate::system::has_mangohud32(),
            _ => crate::runner::which(self.bin()).is_some(),
        }
    }

    /// The pkexec command that installs it, if this system can do that.
    pub fn install_cmd(self, has: impl Fn(&str) -> bool) -> Option<Vec<String>> {
        if !has("pkexec") {
            return None;
        }
        let m = Manager::detect(&has)?;
        let pkg = self.package(m)?;
        let mut v = vec!["pkexec".to_string()];
        v.extend(m.install_args().iter().map(|s| s.to_string()));
        v.push(pkg.to_string());
        Some(v)
    }
}

/// Any 7-Zip build: p7zip ships `7z`/`7za`/`7zr`, the upstream port ships `7zz`.
pub fn seven_zip() -> Option<std::path::PathBuf> {
    ["7z", "7zz", "7za", "7zr"].into_iter().find_map(crate::runner::which)
}

pub fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(names: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |c: &str| names.contains(&c)
    }

    #[test]
    fn install_cmd_picks_the_host_manager_and_package() {
        assert_eq!(
            Dep::MangoHud.install_cmd(only(&["pkexec", "apt-get"])).unwrap().join(" "),
            "pkexec apt-get install -y mangohud"
        );
        assert_eq!(
            Dep::GameMode.install_cmd(only(&["pkexec", "pacman"])).unwrap().join(" "),
            "pkexec pacman -S --noconfirm --needed gamemode"
        );
        assert_eq!(
            Dep::Bubblewrap.install_cmd(only(&["pkexec", "zypper"])).unwrap().join(" "),
            "pkexec zypper --non-interactive install bubblewrap"
        );
        assert_eq!(
            Dep::Ffmpeg.install_cmd(only(&["pkexec", "dnf"])).unwrap().join(" "),
            "pkexec dnf install -y ffmpeg-free"
        );
    }

    #[test]
    fn no_install_offer_when_it_cannot_work() {
        // No pkexec, no known manager, or no package on that distro: nothing to offer
        // rather than a button that fails.
        assert!(Dep::MangoHud.install_cmd(only(&["apt-get"])).is_none());
        assert!(Dep::MangoHud.install_cmd(only(&["pkexec"])).is_none());
        assert!(Dep::Umu.install_cmd(only(&["pkexec", "apt-get"])).is_none());
        assert!(Dep::Umu.install_cmd(only(&["pkexec", "pacman"])).is_some());
    }
}
