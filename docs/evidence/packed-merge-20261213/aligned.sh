#!/usr/bin/env bash
# Diagnostic only. Keep the ordinary release binaries as the primary comparison.
# Run after build-merge.sh trial in the disposable benchmark export.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
ref=c3bcc6b8ac1ddc29d751bc4b2995d6d7915aeb25
test -e trial/trial.time && test ! -e aligned
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
mkdir aligned
cp src/src/packed.rs aligned/trial.rs
git -C "$repo" show "$ref:src/packed.rs" > aligned/base.rs
patch --batch --fuzz=0 aligned/base.rs -o aligned/expected.rs < "$here/trial.patch"
cmp aligned/expected.rs aligned/trial.rs
trap 'cp aligned/trial.rs src/src/packed.rs' EXIT
for side in trial base; do
    if [[ "$side" == base ]]; then cp aligned/base.rs src/src/packed.rs; fi
    for mode in time alloc; do
        flags=()
        if [[ "$mode" == alloc ]]; then flags+=(--features allocations); fi
        cargo rustc --locked --release --bin getter --manifest-path src/tests/proof/codec_benchmark/Cargo.toml \
            "${flags[@]}" -- -C llvm-args=-align-loops=64
        cp target/release/getter "aligned/$side.$mode"
    done
done
