#!/bin/sh
# Builds dist/Igloo_<ver>_x86_64.AppImage. Downloads appimagetool on first run.
set -e
cd "$(dirname "$0")/.."
ver=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)"/\1/')
appdir="dist/appdir"
tool="dist/appimagetool-x86_64.AppImage"
rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/icons/hicolor/256x256/apps" "$appdir/usr/share/applications"
cp target/release/igloo "$appdir/usr/bin/igloo"
cp ~/.local/share/icons/hicolor/256x256/apps/igloo.png "$appdir/usr/share/icons/hicolor/256x256/apps/" 2>/dev/null || true
cp ~/.local/share/icons/hicolor/256x256/apps/igloo.png "$appdir/igloo.png" 2>/dev/null || true
cat > "$appdir/usr/share/applications/igloo.desktop" <<DESK
[Desktop Entry]
Type=Application
Version=1.0
Name=Igloo
GenericName=Game Launcher
Comment=A fast native Linux game launcher with per-game internet isolation and hardware auto-tuning
Exec=igloo %U
Icon=igloo
Terminal=false
Categories=Game;
Keywords=game;games;proton;wine;umu;launcher;
StartupNotify=true
StartupWMClass=igloo
DESK
sed 's|Exec=/usr/bin/igloo %U|Exec=igloo %U|' "$appdir/usr/share/applications/igloo.desktop" > "$appdir/igloo.desktop"
cp packaging/appdir-apprun.sh "$appdir/AppRun"
chmod +x "$appdir/AppRun"
mkdir -p dist
[ -f "$tool" ] || curl -sSfL --max-time 120 -o "$tool" \
  "https://github.com/AppImage/AppImageKit/releases/latest/download/appimagetool-x86_64.AppImage"
chmod +x "$tool"
# No fuse? Extract instead of mounting.
if "$tool" --version >/dev/null 2>&1; then
  "$tool" "$appdir" "dist/Igloo_${ver}_x86_64.AppImage"
else
  "$tool" --appimage-extract >/dev/null
  ./squashfs-root/AppRun "$appdir" "dist/Igloo_${ver}_x86_64.AppImage"
fi
echo "built dist/Igloo_${ver}_x86_64.AppImage"
