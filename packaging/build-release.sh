#!/bin/sh
# Builds the release binary with every machine-specific path (home folder,
# cargo registry, rustup toolchain, checkout location) rewritten to neutral
# prefixes, so nothing about the build machine ends up inside the binary.
# Then packages the .deb and AppImage from it. Used locally and by CI.
set -e
cd "$(dirname "$0")/.."
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
export RUSTFLAGS="--remap-path-prefix=$cargo_home/registry/src=/cargo --remap-path-prefix=$cargo_home/git/checkouts=/cargo-git --remap-path-prefix=$rustup_home=/rustup --remap-path-prefix=$PWD=/igloo --remap-path-prefix=$HOME=/build ${RUSTFLAGS:-}"
cargo build --release --locked ${CARGO_JOBS:+-j "$CARGO_JOBS"}
if strings target/release/igloo | grep -q "$HOME"; then
    echo "release binary still contains $HOME - refusing to package" >&2
    exit 1
fi
./packaging/build-deb.sh
./packaging/build-appimage.sh
