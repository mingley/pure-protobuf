#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
here="$study/../packed-segments-20261212"
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base=$1
name=$2
out=$PWD
mkdir "build-$name"
mkdir -p "$out/segments" "$out/controls"
cd "build-$name"
source <(sed -n '/^mkdir src$/,/^export CARGO_INCREMENTAL=/p' "$here/replay.sh")
cp segments.rs "$consumer/src/bin/segments.rs"
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin pbrs-codec-proof --bin segments "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/segments" "$out/segments/$name.$mode"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$out/controls/$name.$mode"
done
