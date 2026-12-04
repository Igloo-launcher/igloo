#!/bin/sh
# AppRun for the Igloo AppImage: exec the bundled binary.
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/igloo" "$@"
