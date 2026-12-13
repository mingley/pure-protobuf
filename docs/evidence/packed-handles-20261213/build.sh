#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=9a0e0cc7f6b8a4b48bbcfb5cc5f05fdcf5b328be
prior="$here/../packed-share-20261213"
consumer=src/tests/proof/codec_benchmark
case "$1" in
    base)
        bash "$prior/prepare.sh" base
        git -C "$repo" archive "$base" src | tar -C src -xf -
        # Match batch and latency inputs. The earlier latency harness supplies
        # a fixed 256, so make its 16-ID override explicit here.
        sed -e '/let tails =/a\    let n = if tails { 16 } else { n };' \
            -e '/let a = |msg: p::Ids/i\    if matches!(mode, "parse" | "input" | "first") { return diagnose(mode, peer, iters, tails, \&source); }' \
            "$consumer/src/bin/ownership.rs" > "$consumer/src/bin/handles.rs"
        cat "$here/diagnostics.rs" >> "$consumer/src/bin/handles.rs" ;;
    trial) patch -d src -p1 --fuzz=0 --batch < "$here/trial.patch" ;;
    *) exit 2 ;;
esac
sha256sum --check "$here/sources.sha256"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin handles --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/handles "$1.$mode"
done
