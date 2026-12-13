#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
test -f probe/src/main.rs
for backend in upb python; do
    PROTOCOL_BUFFERS_PYTHON_IMPLEMENTATION="$backend" python3 -B "$study/packed.py"
done
mkdir -p probe/src/bin
test ! -e probe/src/bin/packed.rs
cp "$study/packed.rs" probe/src/bin/
trap 'rm -f probe/src/bin/packed.rs' EXIT
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target"
cargo run --release --locked --manifest-path probe/Cargo.toml --bin packed
