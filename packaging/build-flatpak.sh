#!/bin/sh
# Builds and installs the Igloo flatpak (user install). Needs flatpak-builder
# and the Freedesktop SDK: sudo apt install flatpak-builder, or
#   flatpak install --user flathub org.flatpak.Builder org.freedesktop.Sdk//25.08
set -e
cd "$(dirname "$0")"

# Prefer the native binary; fall back to the org.flatpak.Builder Flatpak when
# the host has only that (Mint/Ubuntu commonly ship it this way now).
if command -v flatpak-builder >/dev/null 2>&1; then
    BUILDER="flatpak-builder"
elif flatpak info org.flatpak.Builder >/dev/null 2>&1; then
    BUILDER="flatpak run org.flatpak.Builder"
else
    echo "flatpak-builder not found. Install it with:" >&2
    echo "  sudo apt install flatpak-builder" >&2
    echo "or:" >&2
    echo "  flatpak install --user flathub org.flatpak.Builder" >&2
    exit 1
fi

# Stage the release binary next to the manifest. The sandbox resolves
# relative paths inside its own fs view, so `../../target/release/igloo`
# escapes the view; staging a local copy sidesteps that.
RELEASE="../target/release/igloo"
if [ ! -f "$RELEASE" ]; then
    echo "Release binary not found at $RELEASE" >&2
    echo "Run: taskset -c 0,1 nice -n 19 ionice -c 3 ~/.cargo/bin/cargo build --release -j 1" >&2
    exit 1
fi
cp "$RELEASE" igloo-bin
trap 'rm -f igloo-bin' EXIT

$BUILDER --user --install --force-clean \
    --repo="$HOME/.local/share/flatpak/repo" appdir-flatpak igloo-flatpak.json
echo "run with: flatpak run gl.igloo.launcher"
