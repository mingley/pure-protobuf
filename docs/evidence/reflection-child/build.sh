#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
label=$1
ref=$2
test -e probe/src/main.rs
git -C "$repo" archive "$ref" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
if [[ $# == 3 ]]; then patch -p1 -d probe/pbrs-0.2.4 < "$3"; fi
touch probe/pbrs-0.2.4/src/dynamic.rs
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked --manifest-path probe/Cargo.toml
cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.1"
cargo build --release --locked --manifest-path probe/Cargo.toml --features measure-alloc
cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.alloc"
python3 -B profile.py "$label"
