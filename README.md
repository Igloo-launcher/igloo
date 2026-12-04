# Igloo

A fast, bloat-free, native Rust game launcher for Linux.

Igloo imports your installed games from Steam, Epic (via [legendary](https://github.com/Heroic-Games-Launcher/legendary)), Heroic and [Faugus](https://github.com/sunsettechuiler/faugus-launcher), and launches anything else through Proton/Wine with sensible defaults already set. One binary, no runtime dependencies beyond what your distro already ships.

![Igloo](docs/igloo.png)

## Features

- **Native, tiny and fast** — egui/eframe in pure Rust. The shipped binary is ~9 MB; no Electron, no Python, no web views.
- **Auto-import** — finds your installed games from Steam, Epic, Heroic (Epic/GOG/Amazon/sideload) and Faugus automatically; read-only, never touches their data.
- **Hardware-aware auto-tuning** — detects your GPU, VRAM, `/dev/ntsync`, refresh rate and sets the launch environment for you: NVAPI on NVIDIA, RADV GPL on AMD, shader caches, low-VRAM guards, smart FPS caps.
- **Per-game offline isolation** — an internet kill switch per game (bubblewrap/firejail/unshare) so online-only launchers and telemetry stay off while you play.
- **Epic Games built in** — sign in with a real webview dialog (or paste the code), browse/install/update/move Epic games via legendary, multiple accounts.
- **Frame generation & upscaling** — [lsfg-vk](https://github.com/Pancake/lsfg-vk) lossless frame gen and [OptiScaler](https://github.com/cdozdil/OptiScaler) deploy per game, off by default.
- **Downloads queue** — updates wait in a queue until you start them; nothing downloads behind your back unless you turn it on.
- **Covers, banners and wordmarks** — keyless art from Steam/Epic caches, clean logo-free heroes, transparent title logos; no API key needed (SteamGridDB optional).
- **Proton manager** — fetch and install Proton-CachyOS, GE-Proton, Proton-EM, Wine-GE straight from GitHub.
- **Start menu & taskbar** — per-game shortcuts with the game's own icon, panel pinning, all from inside the app.
- **Big Picture** — a keyboard-driven cover grid (F11 from anywhere, arrows/WASD, Enter to play).
- **Game info for Linux** — ProtonDB ratings and AreWeAntiCheatYet status right on the game page.

## Install

Grab a build from the [releases](../../releases) page, then:

- **Deb**: `sudo apt install ./igloo_0.1.0_amd64.deb`
- **AppImage**: `chmod +x Igloo_0.1.0_x86_64.AppImage && ./Igloo_0.1.0_x86_64.AppImage --install`
- **Flatpak** (built from source): `packaging/build-flatpak.sh`, then `flatpak run gl.igloo.launcher`

`--install` copies the binary to `~/.local/bin`, writes the menu entry and icon; `--uninstall` removes them.

### Requirements

A Linux desktop (X11 or Wayland), 64-bit. Optional tools that unlock more: `bubblewrap` or `firejail` (per-game offline), `mangohud` (FPS counter), `gamemoderun`, Steam + Proton (Windows games), `legendary` for Epic. Cover art fetching shells out to `curl` (as does legendary); without it the launcher still works, covers just fall back to a letter tile.

The binary dlopens the desktop's windowing stack at runtime, so a minimal install (or the AppImage) needs the usual X11 client libraries present: `libx11-6`, `libxcursor1`, `libxrandr2`, `libxi6`, `libxinerama1`, `libxrender1`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libwayland-client0`, `libegl1`, `libgl1`. The `.deb` declares all of these itself, so only AppImage and manual-build users on slim systems ever need to think about them.

## Building

```sh
cargo build --release
```

That is the whole story: no codegen, no subprojects. `packaging/build-deb.sh`, `build-appimage.sh` and `build-flatpak.sh` package the release binary.

## Dependencies

- [eframe](https://github.com/emilk/egui) 0.37 (Apache-2.0), serde, serde_json, libc — the only crates.
- [Phosphor Icons](https://github.com/phosphor-icons/web) Bold (MIT, embedded).
- [Inter](https://github.com/rsms/inter) typeface (embedded).
- [legendary](https://github.com/Heroic-Games-Launcher/legendary) (GPL-3.0) is run as a subprocess for Epic, never linked.
- The [UMU database](https://github.com/Open-Wine-Components/umu-database) is embedded as CSV for game id resolution.
- ProtonDB and [AreWeAntiCheatYet](https://areweanticheatyet.com) data are fetched anonymously and cached locally.

## License

MIT — see [LICENSE](LICENSE). Third-party assets keep their own licenses as noted above.
