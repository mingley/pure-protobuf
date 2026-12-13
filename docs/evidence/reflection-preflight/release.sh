#!/usr/bin/env bash
# Use the same locked consumer in a second, default release build.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
label=$1
test -f probe/src/main.rs
git -C "$repo" archive "$2" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
if [[ $# == 3 ]]; then patch -p1 -d probe/pbrs-0.2.4 < "$3"; fi
touch probe/pbrs-0.2.4/src/dynamic.rs
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_TARGET_DIR="$PWD/release"
cargo build --release --locked --manifest-path probe/Cargo.toml
cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.0"
