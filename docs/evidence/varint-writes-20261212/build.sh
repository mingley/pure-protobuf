#!/usr/bin/env bash
# From an empty scratch directory, pass the checkout and then base or candidate.
set -euo pipefail
repo=${1:?checkout}
variant=${2:?base or candidate}
here=$(cd "$(dirname "$0")/../scalar-encode-20261212" && pwd)
case "$variant" in
    base) revision=4c14a2912add1986a71ab42b91b1defc2b6517ae ;;
    candidate) revision=60816a5eb66db850cd66a906bd51d6052c62ca2d ;;
    *) exit 2 ;;
esac
# Later comparisons can use the same generated driver at another pinned source.
revision=${3:-$revision}

mkdir "$variant"
git -C "$repo" archive "$revision" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$variant"
crate=$variant/tests/proof/codec_benchmark
driver=$crate/src/main.rs
sed -i '/^fn sum(/,$d' "$driver"
sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
    "$here/../repeated-extend-20261212/append.rs" >> "$driver"
sed -e "/^    match op.as_str() {/r $here/controls.rs" \
    -e "/^    match op.as_str() {/r $here/../packed-mutation-20261212/mutation.rs" \
    -e "/^    match op.as_str() {/r $here/../packed-output-20261212/encode.rs" \
    -e "/^    match op.as_str() {/r $here/../long-varint-20261212/widths.rs" \
    -e "/^    match op.as_str() {/r $here/scalars.rs" \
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
            for op in set setsize setbuffer size buffer owned scalar batch; do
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
