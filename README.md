# Igloo

A native game launcher for Linux, written in Rust.

Igloo finds the games you already have installed through Steam, Heroic, Lutris and Faugus, plus your Epic library via [legendary](https://github.com/Heroic-Games-Launcher/legendary). Anything else can be added by hand and launched through Proton or Wine with sane defaults already set. It is one binary and it does not need a runtime of its own.

![Igloo](docs/igloo.png)

## What it does

- Small and quick. egui/eframe in plain Rust, about 9 MB installed. No Electron, no Python, no web view.
- Import without touching anything. It reads Steam, Heroic, Lutris and Faugus data straight from their files, so those launchers do not have to be running or even installed.
- Tuning that matches your machine. It reads your GPU, VRAM, refresh rate and whether `/dev/ntsync` exists, then sets the launch environment: NVAPI on NVIDIA, RADV GPL on AMD, shader caches, a VRAM guard for 8 GB cards, and an FPS cap that follows your refresh rate.
- An internet kill switch per game, using bubblewrap, firejail or unshare. Handy for launchers that phone home, and for playing offline on purpose.
- Epic Games built in. Sign in with a real login window, or paste the code by hand. Install, update and move games through legendary, and keep more than one account.
- Frame generation and upscaling. [lsfg-vk](https://github.com/Pancake/lsfg-vk) and [OptiScaler](https://github.com/cdozdil/OptiScaler) can be set up per game. Both are off until you turn them on.
- Downloads wait for you. Updates sit in a queue until you press Start, and nothing downloads on its own.
- Art without an API key. Covers come from Steam and the Epic/Heroic caches, banners use the clean wide art, and the game's own title logo goes on top. SteamGridDB is optional if you have a key.
- Proton downloads. Fetch Proton-CachyOS, GE-Proton, Proton-EM or Wine-GE from GitHub and install them without leaving the app.
- Shortcuts. Add a game to the start menu with its own icon, or pin the launcher to your panel.
- Big Picture. A cover grid you can drive with a keyboard or a controller. Arrows or WASD to move, Enter to play, F10 to leave.
- Linux game info. ProtonDB rating and AreWeAntiCheatYet status on each game page, so you know what works before you launch it.

## Status

This is a 0.1.1 hobby project. It was built quickly, with AI coding tools doing a lot of the
writing and a human reviewing and testing the result. Expect rough edges, and please open an
issue when something is wrong.

## Install

Download a package from the [latest release](../../releases/latest).

**Debian / Ubuntu / Mint**

```
sudo apt install ./igloo_0.1.1_amd64.deb
```

**Flatpak** (any distro)

```
flatpak install --user ./Igloo_0.1.1_x86_64.flatpak
flatpak run gl.igloo.launcher
```

**Flathub**

Submitted as `io.github.Igloo_launcher.Igloo`; the submission is waiting on review. Until it is listed there is no `flatpak install flathub ...` command to give, and the bundle above is the same program.

**AppImage** (any distro)

```
chmod +x Igloo_0.1.1_x86_64.AppImage
./Igloo_0.1.1_x86_64.AppImage --install
```

For the AppImage, `--install` puts the binary in `~/.local/bin` and adds the menu entry and icon. `--uninstall` takes them back out.

### Requirements

A 64-bit Linux desktop on X11 or Wayland. Everything else is optional: `bubblewrap` or `firejail` for the kill switch, `mangohud` for the FPS counter, `gamemoderun`, Steam with Proton for Windows games, and `legendary` for Epic. Cover art is downloaded with `curl`. Without it the launcher still runs and covers fall back to a letter tile.

The binary loads the windowing libraries at runtime, so a small system or a manual AppImage needs the usual X11 client packages: `libx11-6`, `libxcursor1`, `libxrandr2`, `libxi6`, `libxinerama1`, `libxrender1`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libwayland-client0`, `libegl1`, `libgl1`. The deb lists all of them as dependencies, so only AppImage and source builds on minimal systems have to care.

`pciutils` (the `lspci` command) is how the graphics card is named. Without it the launcher still runs, but the Overview card reads "Unknown" for the GPU.

The AppImage needs FUSE to mount itself. Most distributions ship it; on Fedora install `fuse` (`sudo dnf install fuse`) first.

## Command line

Everything the window does can also be driven headless, over SSH or from a script:

```sh
igloo --cli list              # id, name, store, type, playtime
igloo --cli info elden-ring   # exe, prefix, args, isolation, log path
igloo --cli play "ELDEN RING" # starts it with tuning and isolation applied
igloo --cli running           # what is running now
igloo --cli stop elden-ring
igloo --cli shortcut add "ELDEN RING"   # start menu entry for one game
igloo --cli shortcut remove elden-ring
```

`igloo --cli help` lists the rest: `search`, `tune` (`--all` for every game), `import` (`steam`, `heroic`, `lutris`, `faugus` or `all`, with `--dry-run`) and `stores` for your Epic shelf. `play` prints the game's output and waits for it, while `play --detach` returns immediately and leaves the game running. `list` and `info` accept `--json` for scripting. None of these open a window.

## Building

```sh
cargo build --release
```

That is all of it. There is no codegen step and no submodule to fetch. The scripts in `packaging/` turn the release binary into a deb, an AppImage or a Flatpak.

## Credits

- [eframe](https://github.com/emilk/egui) 0.37 (Apache-2.0), serde, serde_json and libc. Those are the only crates.
- [Phosphor Icons](https://github.com/phosphor-icons/web) Bold (MIT, embedded).
- [Inter](https://github.com/rsms/inter) typeface (embedded).
- [legendary](https://github.com/Heroic-Games-Launcher/legendary) (GPL-3.0) runs as a separate program for Epic. It is never linked into Igloo.
- The [UMU database](https://github.com/Open-Wine-Components/umu-database) is embedded as CSV and used to match games to their ids.
- ProtonDB and [AreWeAntiCheatYet](https://areweanticheatyet.com) data is fetched anonymously and cached on disk.
- Store logos belong to their stores. They are used here to label where a game came from.

## License

MIT. See [LICENSE](LICENSE).
