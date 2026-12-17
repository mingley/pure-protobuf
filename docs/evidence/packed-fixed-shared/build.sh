#!/usr/bin/env bash
# From repo root run bash path/to/build.sh REVISION /absolute/new/build-dir
set -euo pipefail
repo=$(git rev-parse --show-toplevel)
script=$(cd "$(dirname "$0")" && pwd)
study="$script"
rev=${1:?revision}
dest=${2:?new output directory}
mkdir -- "$dest"
cd -- "$dest"
here="$repo/docs/evidence/packed-fixed-20261212"
loop="$repo/docs/evidence/packed-loop-20261212"
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh" | sed 's/CARGO_BUILD_JOBS=3/CARGO_BUILD_JOBS=1/')
source <(sed -n '/^meter=/,/^} > clocks.rs/p' "$loop/build.sh" | sed 's/CARGO_BUILD_JOBS=3/CARGO_BUILD_JOBS=1/')
mkdir -p "$crate/src/bin"
{
    cat clocks.rs
    sed '/^fn built(/,/^fn expected(/{ /^fn expected(/!d; }; /^fn check()/,$d' "$here/fixed.rs" |
        sed 's#../../../../bench/#../../../../../bench/#'
    cat "$script/merge.rs"
} > "$crate/src/bin/merge.rs"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin merge "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/merge" "merge.$mode"
done
