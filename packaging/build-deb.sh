#!/bin/sh
# Builds dist/igloo_<ver>_amd64.deb from the release binary. No build deps.
set -e
cd "$(dirname "$0")/.."
ver=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')
root="dist/debroot"
rm -rf "$root"
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/icons/hicolor/256x256/apps"
cp target/release/igloo "$root/usr/bin/igloo"
# Icons: reuse the ones --install already wrote (written by the same icon_rgba code).
cp ~/.local/share/icons/hicolor/256x256/apps/igloo.png "$root/usr/share/icons/hicolor/256x256/apps/" 2>/dev/null || true
cat > "$root/usr/share/applications/igloo.desktop" <<DESK
[Desktop Entry]
Type=Application
Version=1.0
Name=Igloo
GenericName=Game Launcher
Comment=A fast native Linux game launcher with per-game internet isolation and hardware auto-tuning
Exec=/usr/bin/igloo %U
Icon=igloo
Terminal=false
Categories=Game;
Keywords=game;games;proton;wine;umu;launcher;
StartupNotify=true
StartupWMClass=igloo
DESK
# The binary dlopens the X11/Wayland/GL stack at runtime (winit/x11-dl), so a
# minimal Debian/Ubuntu needs these declared or igloo installs but cannot open
# a window. Mirrors the libs probed by x11-dl/wgpu (verified with `strings`).
cat > "$root/DEBIAN/control" <<CTRL
Package: igloo
Version: $ver
Section: games
Priority: optional
Architecture: amd64
Maintainer: Igloo Launcher <364635034+Igloo-launcher@users.noreply.github.com>
Depends: libc6 (>= 2.35), libx11-6, libx11-xcb1, libxcursor1, libxrandr2, libxi6, libxinerama1, libxrender1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1, libegl1, libgl1
Description: Igloo, a fast, bloat-free native Linux game launcher
 Hardware-aware tuning, per-game internet isolation, Epic Games support
 through legendary, Proton/Wine via umu-run, lsfg-vk frame generation and
 OptiScaler. A single static-ish binary with no runtime dependencies beyond
 the system GL stack.
CTRL
dpkg-deb --build --root-owner-group "$root" "dist/igloo_${ver}_amd64.deb"
echo "built dist/igloo_${ver}_amd64.deb"
