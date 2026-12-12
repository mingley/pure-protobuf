#!/usr/bin/env bash
# Create a separate target directory per revision even when Cargo versions match.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
run=$PWD
rev=$1
label=$2
merge="$study/../packed-wire-merge-20261212"
loop="$study/../packed-loop-20261212"
here="$study/../packed-fixed-20261212"
mkdir -p "$run/merge" "$run/cycle"
mkdir "build-$label"
cd "build-$label"
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
source <(sed -n '/^meter=/,/^} > clocks.rs/p' "$loop/build.sh")
mkdir -p "$crate/src/bin"
{
    cat clocks.rs
    sed '/^fn built(/,/^fn expected(/{ /^fn expected(/!d; }; /^fn check()/,$d' "$here/fixed.rs" |
        sed 's#../../../../bench/#../../../../../bench/#'
    cat "$merge/merge.rs"
} > "$crate/src/bin/merge.rs"
{
    cat clocks.rs
    sed '/^fn check()/,$d' "$here/fixed.rs" | sed 's#../../../../bench/#../../../../../bench/#'
    cat "$loop/cycle.rs"
} > "$crate/src/bin/cycle.rs"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin merge --bin cycle "${flags[@]}"
    for bin in merge cycle; do
        cp "$CARGO_TARGET_DIR/release/$bin" "$run/$bin/$label.$mode"
    done
done
