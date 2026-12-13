#!/usr/bin/env bash
# Run from a fresh scratch directory, reusing the same path for both builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
earlier=$here/../scalar-merge-20261213
base=2b9ccd49ee899978186e6a52f40a85a5168f22da
case "$1" in
    base)
        mkdir -p src
        git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark | tar -x -C src
        ;;
    trial)
        git -C "$repo" show "${2:?pass the trial commit}:src/wire.rs" > src/src/wire.rs
        if [[ ${3:-} == sliced ]]; then
            patch --fuzz=0 --batch -s -p1 -d src < "$here/sliced.patch"
        fi
        touch src/src/lib.rs src/tests/proof/codec_benchmark/build.rs
        ;;
    *) exit 2 ;;
esac
crate=src/tests/proof/codec_benchmark
mkdir -p "$crate/src/bin"
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$here/../packed-construction-20261211/packed.rs"
    cat "$here/widths.rs"
    sed -e '/let size = if tails/a\    let input = mode; let mode = match input { "width" | "mixed" => "wire", _ => input };' \
        -e '/assert_eq!(native.serialize().unwrap(), bytes);/a\            let bytes = if input == "mixed" { mixed() } else { bytes };' \
        -e '/if size == "1" {/i\    if input == "width" || input == "mixed" { return bench!(Id, id_of_width(size.parse().unwrap()), r::Id { id: 5 }); }' \
        "$earlier/merge.rs"
} > "$crate/src/bin/merge.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
for mode in alloc time; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --manifest-path "$crate/Cargo.toml" --bin merge "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/merge" "$1.$mode"
    "./$1.$mode" pbrs width 4 10000
done
