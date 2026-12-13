#!/usr/bin/env bash
# Run in a new scratch directory. Use one source path for both revisions.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
root="$here/../.."
base=4a1bb821a4780b491e5f95dcff39a1334ff842fd
mkdir src normal shuffled
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -xf - -C src
crate=src/tests/proof/codec_benchmark
mkdir -p "$crate/src/bin"
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$root/packed-construction-20261211/packed.rs"
    sed -n '/^fn sample(/,/^}/p' "$root/scalar-merge-20261213/merge.rs"
    cat "$here/../widths.rs" "$here/splits.rs"
} > "$crate/src/bin/splits.rs"

export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin splits)
for rev in base trial; do
    if [[ $rev == trial ]]; then
        patch --batch --fuzz=0 -s -p1 -d src < "$here/../continuations/xor.patch"
        test "$(git hash-object src/src/wire.rs)" = fe1113aab1089d90f4f22bf4ea95384d176f6080
    fi
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        for link in normal shuffled; do
            if [[ $link == shuffled ]]; then
                flags+=(-- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73')
            fi
            "${build[@]}" "${flags[@]}"
            cp "$CARGO_TARGET_DIR/release/splits" "$link/$rev.$mode"
            "$link/$rev.$mode" verify > mixed.bin
            echo "73ee3836108c27d8a33a633f90454e6338d84c864ec6d97f9a1525362fc44026  mixed.bin" | sha256sum -c -
        done
    done
done
