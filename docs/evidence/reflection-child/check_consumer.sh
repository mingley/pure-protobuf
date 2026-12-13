#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -e child.fds
test -e probe/src/main.rs
mkdir -p probe/src/bin
test ! -e probe/src/bin/check_set.rs
cp "$study/check_set.rs" probe/src/bin/check_set.rs
trap 'rm -f probe/src/bin/check_set.rs' EXIT
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin check_set
