#!/usr/bin/env bash
# Use the same checkout path and generated consumers for both builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
crate=src/tests/proof/codec_benchmark
case "$1" in
    base)
        mkdir -p src
        git -C "$repo" archive f12856d45376b6e1ac79e25a8bb8e6f2b8a1d00e \
            Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark |
            tar -x -C src
        ;;
    trial)
        git -C "${3:-$repo}" show "${2:?pass the trial revision}:src/wire.rs" > src/src/wire.rs
        touch src/src/lib.rs "$crate/build.rs"
        ;;
    *) exit 2 ;;
esac
mkdir -p "$crate/src/bin" alternate
{
    sed '/^fn sum(/,$d' "$crate/src/main.rs"
    sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
        "$here/../packed-construction-20261211/packed.rs"
    cat "$here/../varint-merge-20261213/widths.rs" "$here/encode.rs"
    sed -e '/let size = if tails/a\    let input = mode; let mode = match input { "width" | "mixed" => "wire", _ => input };' \
        -e '/assert_eq!(native.serialize().unwrap(), bytes);/a\            let bytes = if input == "mixed" { mixed() } else { bytes };' \
        -e '/if size == "1" {/i\    if input == "width" || input == "mixed" { return bench!(Id, id_of_width(size.parse().unwrap()), r::Id { id: 5 }); }' \
        -e '/let size = if tails/a\
    if mode == "encode" { return encode_ids(peer, size.parse().unwrap(), iters, tails); }\
    if mode == "vary" { return varying(peer, iters, tails, size == "1"); }
    ' "$here/../scalar-merge-20261213/merge.rs"
} > "$crate/src/bin/merge.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin merge)
for mode in alloc time; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    "${build[@]}" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/merge" "$1.$mode"
    for peer in pbrs prost; do
        "./$1.$mode" "$peer" encode 4 10000
        "./$1.$mode" "$peer" vary 1 10000
    done
done
"${build[@]}" -- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73'
cp "$CARGO_TARGET_DIR/release/merge" "alternate/$1.time"
cp "$1.alloc" "alternate/$1.alloc"
size "$1.time" "alternate/$1.time"
