#!/usr/bin/env bash
# Recheck paired CPU time using Cargo's release defaults without profiling info.
# Run after replay.sh NEW_DIRECTORY, with that same directory as the argument.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
base=3464bb2b7a797b526e9598e5a769aca51a2ef556
trial=5a5ccbecf0d93ff9681fe27def02e65bdf547c62
cd -- "$1"
mkdir release
cp -R vector/probe release/
cp vector/{cases.fds,*.bin} release/
cd release
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_INCREMENTAL=0
for label in base trial; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C probe/pbrs-0.2.4
    touch probe/pbrs-0.2.4/src/dynamic.rs
    cargo build --release --locked --manifest-path probe/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.cpu"
done
python3 -B "$study/controls.py" .. release capture
