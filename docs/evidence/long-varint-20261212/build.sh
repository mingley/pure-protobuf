#!/usr/bin/env bash
# From an empty scratch directory, pass the checkout and then base or candidate.
set -euo pipefail
repo=${1:?checkout}
variant=${2:?base or candidate}
here=$(cd "$(dirname "$0")" && pwd)
case "$variant" in
    base) revision=3f51fc318ef9e8ef395b96cc5361c52f5a17d66c ;;
    candidate) revision=c9057205577e2f3334751df35e64a778ab17b5dd ;;
    *) exit 2 ;;
esac

mkdir "$variant"
git -C "$repo" archive "$revision" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$variant"
crate=$variant/tests/proof/codec_benchmark
driver=$crate/src/main.rs
sed -i '/^fn sum(/,$d' "$driver"
sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
    "$here/../repeated-extend-20261212/append.rs" >> "$driver"
sed -e "/^    match op.as_str() {/r $here/../packed-mutation-20261212/mutation.rs" \
    -e "/^    match op.as_str() {/r $here/../packed-output-20261212/encode.rs" \
    -e "/^    match op.as_str() {/r $here/widths.rs" \
    "$here/../repeated-copy-20261212/copy.rs" >> "$driver"

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    for peer in pbrs prost; do
        for width in {1..10}; do
            for op in scalar batch; do
                "./$variant.$mode" "$peer" "$op" "$width" 3
            done
        done
        for op in emit negative widths warm first; do
            # Odd counts check that the changed value survives serialization.
            "./$variant.$mode" "$peer" "$op" 64 3
        done
    done
done
sha256sum "$variant/src/wire.rs" "$driver" "$variant.cpu" "$variant.alloc"
