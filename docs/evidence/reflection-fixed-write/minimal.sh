#!/usr/bin/env bash
# Build PK-18p's second consumer against the same privately extracted crate.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
label=$1
git -C "$repo" archive "$2" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
if [[ $# == 3 ]]; then patch -p1 -d probe/pbrs-0.2.4 < "$3"; fi
touch probe/pbrs-0.2.4/src/dynamic.rs
test ! -e probe/src/shared.rs
test ! -e full.rs
cp probe/src/main.rs full.rs
trap 'mv full.rs probe/src/main.rs; rm -f probe/src/shared.rs' EXIT
python3 -B - <<'PY'
from pathlib import Path
src = Path("full.rs").read_text()
clock = src.index('#[cfg(not(feature = "measure-alloc"))]\nfn clock()')
Path("probe/src/shared.rs").write_text(src[:src.index("fn main()")] + src[clock:])
PY
cp "$study/../reflection-one-control/minimal.rs" probe/src/main.rs
export CARGO_INCREMENTAL=0
for d in 1 0; do
    export CARGO_PROFILE_RELEASE_DEBUG=$d CARGO_TARGET_DIR="$PWD/target"
    if [[ $d == 0 ]]; then CARGO_TARGET_DIR="$PWD/release"; fi
    cargo build --release --locked --offline --manifest-path probe/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/reflection-screen" "minimal-$label.$d"
done
