#!/usr/bin/env bash
# Extract the same generated consumer at each pin in a new scratch directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
mkdir -- "${1:?new scratch directory}"
cd -- "$1"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
crate=tests/proof/codec_benchmark
for sha in 2b9ccd49ee899978186e6a52f40a85a5168f22da 8a8681824f7bc4dd8e7021816c5833776933ca3d; do
    git -C "$repo" archive "$sha" Cargo.toml Cargo.lock README.md build.rs src proto vendor "$crate" | tar -x
    mkdir -p "$crate/src/bin"
    cp "$here/peer.rs" "$crate/src/bin/peer.rs"
    touch src/lib.rs src/wire.rs "$crate/build.rs"
    cargo build --manifest-path "$crate/Cargo.toml" --locked --bin peer
    echo "$sha"
    python3 -B "$here/peer.py" "$CARGO_TARGET_DIR/debug/peer"
done
