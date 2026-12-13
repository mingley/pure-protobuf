#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
label=$1
test -f probe/src/main.rs
git -C "$repo" archive "$2" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
if [[ $# == 3 ]]; then patch -p1 -d probe/pbrs-0.2.4 < "$3"; fi
touch probe/pbrs-0.2.4/src/dynamic.rs
mkdir -p probe/src/bin
test ! -e probe/src/bin/emissions.rs
cp "$study/emissions.rs" probe/src/bin/
trap 'rm -f probe/src/bin/emissions.rs' EXIT
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin emissions \
    --features pbrs/copy-counts > "$label.csv"
