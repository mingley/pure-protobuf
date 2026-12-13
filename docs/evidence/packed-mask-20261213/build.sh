#!/usr/bin/env bash
# Run in a fresh directory. Reuse PK-04y's generated consumer and inputs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
ref=6eec0c70a488899d83a11e2f005fe1de92a855b3
prev="$here/../packed-getter-20261213"
consumer=src/tests/proof/codec_benchmark
case "$1" in
    base)
        test ! -e src
        sed '/^export CARGO_TARGET_DIR/,$d' "$prev/build.sh" > prepare.sh
        bash -c 'source prepare.sh' "$prev/build.sh" base
        git -C "$repo" archive "$ref" src | tar -x -C src
        patch --fuzz=0 --batch -p1 -d "$consumer/src/bin" < "$here/getter.patch" ;;
    first|trial)
        git -C "$repo" archive "$ref" src/wire.rs | tar -x -C src
        patch --fuzz=0 --batch -p1 -d src < "$here/$1.patch" ;;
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
