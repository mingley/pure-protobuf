#!/usr/bin/env bash
# Build the independent single-run ID consumer used by PK-04g.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
here="$study/../packed-segments-20261212"
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base="$1"
out="$2"
source <(sed -n '/^mkdir src$/,/^export CARGO_INCREMENTAL=/p' "$here/replay.sh")
if [[ ${3:-} == held ]]; then (cd src && patch --batch --fuzz=0 -p1 < "$study/reuse.patch"); fi
if [[ ${3:-} == branch ]]; then (cd src && patch --batch --fuzz=0 -p1 < "$study/branch/generator.patch"); fi
for mode in time alloc; do
    args=()
    if [[ $mode == alloc ]]; then args+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin pbrs-codec-proof "${args[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$out.$mode"
done
