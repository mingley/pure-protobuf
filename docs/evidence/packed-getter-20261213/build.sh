#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=b5a7777fbac053eec45122f280cc9245bea07346
prior="$here/../packed-share-20261213"
consumer=src/tests/proof/codec_benchmark
case "$1" in
    base)
        bash "$prior/prepare.sh" base
        git -C "$repo" archive "$base" src | tar -C src -xf -
        # Match batch and latency inputs. The earlier latency harness supplies
        # a fixed 256, so make its 16-ID override explicit here.
        sed -e '/let tails =/a\    let n = if tails { 16 } else { n };' \
            -e '/let (mode, layout) = case.split_at/i\    if !case.starts_with("slice") \&\& !case.starts_with("share") { return additional(case, peer, n, iters, tails); }' \
            "$consumer/src/bin/ownership.rs" > "$consumer/src/bin/getter.rs"
        cat "$here/getter.rs" >> "$consumer/src/bin/getter.rs" ;;
    trial) patch -d src -p1 --fuzz=0 --batch < "$here/trial.patch" ;;
    *) exit 2 ;;
esac
sha256sum --check "$here/sources.sha256"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin getter --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/getter "$1.$mode"
done
