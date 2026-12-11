#!/usr/bin/env bash
# Rebuild a pair from the pinned checkout and measure owned generated consumers.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base=3680a6b7330230ccc14e53e952807e24c1e6eba6
trial=${1:?choose prefix, split, bounded, slices, batch or runs}
case "$trial" in
    prefix|split|bounded|slices|batch|runs) ;;
    *) echo "unknown trial" >&2; exit 2 ;;
esac
mkdir -- "${2:?pass a new output directory}"
cd "$2"
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
consumer=src/tests/proof/codec_benchmark
mv "$consumer/src/main.rs" main.rs.orig
cp "$proof/validate.rs" validate.rs
patch --batch --fuzz=0 -p1 < "$prev/inputs.patch"
patch --batch --fuzz=0 -p1 < "$here/inputs.patch"
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$proof/packed.rs" | sed '$d'
    cat validate.rs
} > "$consumer/src/main.rs"
echo "6ce2264e575ceef1e15200b2d4137af6949720e53e7b55f1e70f3c510fb94af7  $consumer/src/main.rs" | sha256sum --check -
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target"
for name in base "$trial"; do
    if [[ $name != base ]]; then
        (cd src && patch --batch --fuzz=0 -p1 < "$here/$trial.patch")
    fi
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$consumer/Cargo.toml" "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$name.$mode"
    done
done
python3 -B "$here/measure_reads.py" paired.csv --capture "$trial"
python3 -B "$here/measure_reads.py" duration.csv --long --capture "$trial"
