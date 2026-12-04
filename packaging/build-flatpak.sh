#!/bin/sh
# Builds and installs the Igloo flatpak (user install). Needs flatpak-builder
# and the Freedesktop SDK: sudo apt install flatpak-builder, or
#   flatpak install --user flathub org.flatpak.Builder org.freedesktop.Sdk//25.08
set -e
cd "$(dirname "$0")"
flatpak-builder --user --install --force-clean \
    --repo="$HOME/.local/share/flatpak/repo" appdir-flatpak gl.igloo.launcher.json 2>/dev/null \
  || flatpak-builder --user --install --force-clean appdir-flatpak igloo-flatpak.json
echo "run with: flatpak run gl.igloo.launcher"
