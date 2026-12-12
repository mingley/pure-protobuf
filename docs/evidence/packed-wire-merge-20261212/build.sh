#!/usr/bin/env bash
# Build in an empty scratch directory with the existing locked comparison consumer.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
here="$study/../packed-fixed-20261212"
loop="$study/../packed-loop-20261212"
rev="$1"
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
if [[ ${3:-} == held ]]; then (cd base && patch --batch --fuzz=0 -p1 < "$study/reuse.patch"); fi
source <(sed -n '/^meter=/,/^} > clocks.rs/p' "$loop/build.sh")
mkdir -p "$crate/src/bin"
{
    cat clocks.rs
    sed '/^fn built(/,/^fn expected(/{ /^fn expected(/!d; }; /^fn check()/,$d' "$here/fixed.rs" |
        sed 's#../../../../bench/#../../../../../bench/#'
    cat "$study/merge.rs"
} > "$crate/src/bin/merge.rs"
if [[ ${3:-} == branch ]]; then (cd base && patch --batch --fuzz=0 -p1 < "$study/branch/generator.patch"); fi
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin merge "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/merge" "$2.$mode"
done
