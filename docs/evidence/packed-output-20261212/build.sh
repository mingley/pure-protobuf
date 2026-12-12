#!/usr/bin/env bash
# From an empty scratch directory, pass the checkout and then base or candidate.
set -euo pipefail
repo=${1:?checkout}
variant=${2:?base or candidate}
here=$(cd "$(dirname "$0")" && pwd)
case "$variant" in
    base) revision=e96cb95dc6c18fc17f7f2ecee7ee2acec4f1447d ;;
    candidate) revision=4372451d5201c85909952b6f254558403bd1acfe ;;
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
    -e "/^    match op.as_str() {/r $here/encode.rs" \
    "$here/../repeated-copy-20261212/copy.rs" >> "$driver"

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    for peer in pbrs prost; do
        for op in emit short double negative widths nine edge warm first cached; do
            # Odd counts check that the changed value survives serialization.
            "./$variant.$mode" "$peer" "$op" 64 3
        done
    done
done
sha256sum "$variant/src/packed.rs" "$driver" "$variant.cpu" "$variant.alloc"
