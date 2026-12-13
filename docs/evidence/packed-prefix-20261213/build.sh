#!/usr/bin/env bash
# Run from an empty output directory. Reuse the previous generated fixtures.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-nine-20261213"
base=bb1f81e9c683a47d1c015af0a570ff0b92f163e4
consumer=src/tests/proof/codec_benchmark
if [[ ! -e base.rs ]]; then
    sed "s/^sha=.*/sha=$base/" "$prior/build.sh" > fixtures.sh
    bash -c 'source fixtures.sh' "$prior/build.sh"
    mkdir switch
    sed -e '/"readblend" | "readnegative"/r '"$here"'/switch.rs' \
        "$consumer/src/main.rs" > "$consumer/src/bin/switch.rs"
    grep -Fq 'readfront' "$consumer/src/bin/switch.rs"
fi
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for revision in "$@"; do
    case "$revision" in
        base) cp base.rs src/src/wire.rs ;;
        trial|bounded)
            cp base.rs src/src/wire.rs
            patch --batch --fuzz=0 src/src/wire.rs < "$here/prefix.patch"
            if [[ $revision == bounded ]]; then
                patch --batch --fuzz=0 src/src/wire.rs < "$here/limit.patch"
            fi ;;
        *) exit 2 ;;
    esac
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --bins --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
        cp target/release/pbrs-codec-proof "groups/$revision.$mode"
        for bin in controls segments switch; do
            cp "target/release/$bin" "$bin/$revision.$mode"
        done
    done
done
