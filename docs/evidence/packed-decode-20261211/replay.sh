#!/usr/bin/env bash
# Build the pinned generated consumer twice and measure both backends.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
proof="$here/../packed-construction-20261211"
base=36a8ca52811bf311f16faa10e5005fa5f54fe58f
trial=${1:?choose direct, widths, last or reserve}
case "$trial" in
    direct|widths|last|reserve) ;;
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
patch --batch --fuzz=0 -p1 < "$here/inputs.patch"
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$proof/packed.rs" | sed '$d'
    cat validate.rs
} > "$consumer/src/main.rs"
echo "7eaac62a47b9a997740246e46953e10812e6d8acba035632f6b00e63f24079f4  $consumer/src/main.rs" | sha256sum --check -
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
python3 -B "$here/compare.py" paired.csv --capture "$trial"
python3 -B "$here/compare.py" duration.csv --long --capture "$trial"
