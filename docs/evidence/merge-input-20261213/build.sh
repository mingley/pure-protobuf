#!/usr/bin/env bash
# Build the pinned generated consumer in a scratch directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
case ${1-} in
    "") pin=4fa36dcd35d791d058655b88d9387583da54a662 ;;
    copy) pin=0c2fb0d8c891d4b93c25345d1049c52808105114 ;;
    *) echo "Usage: bash build.sh [copy]" >&2; exit 2 ;;
esac
mkdir -p src
git -C "$repo" archive "$pin" \
    Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark |
    tar -x -C src
crate=src/tests/proof/codec_benchmark
mkdir -p "$crate/src/bin"
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$here/../packed-construction-20261211/packed.rs"
    sed '/^fn main()/,$d' "$here/../scalar-merge-20261213/merge.rs"
    sed '/^\/\/ One message/,$d' "$here/../varint-merge-20261213/widths.rs"
    if [[ ${1-} == copy ]]; then
        sed '/^fn main()/,$d' "$here/probe.rs"
        cat "$here/copy/probe.rs"
    else
        cat "$here/probe.rs"
    fi
} > "$crate/src/bin/probe.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin probe)
for mode in alloc time; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    "${build[@]}" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/probe" "normal.$mode"
    "${build[@]}" "${flags[@]}" -- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73'
    cp "$CARGO_TARGET_DIR/release/probe" "shuffled.$mode"
done
