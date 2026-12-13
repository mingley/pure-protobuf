#!/usr/bin/env bash
# Run from a scratch directory. Both peers are built together at each revision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
case "$1" in
    base) revision=be667318cb2385ece9b24e01fc930ffb69937e2a ;;
    trial) revision=${2:?pass the candidate commit} ;;
    *) exit 2 ;;
esac
mkdir -p "$1"
git -C "$repo" archive "$revision" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$1"
crate=$1/tests/proof/codec_benchmark
mkdir -p "$crate/src/bin"
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    # Retain the existing Callgrind marker and timer used by measure.py.
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$here/../packed-construction-20261211/packed.rs"
    cat "$here/merge.rs"
} > "$crate/src/bin/merge.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
for mode in alloc time; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --manifest-path "$crate/Cargo.toml" --bin merge "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/merge" "$1.$mode"
    "./$1.$mode" pbrs typed 6 10000
done
