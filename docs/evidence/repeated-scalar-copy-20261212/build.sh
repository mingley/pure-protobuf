#!/usr/bin/env bash
# Run in an empty scratch directory with the checkout and the variant as arguments.
set -euo pipefail
repo=${1:?checkout}
variant=${2:?base or candidate}
here=$(cd "$(dirname "$0")" && pwd)
case "$variant" in
  base) revision=d5231556496b7e8b76e2d4b25c3f9edb3e1a1c96 ;;
  candidate) revision=cbad8724ab673db662cd3ec8c468ef2823bcd409 ;;
  *) exit 2 ;;
esac
mkdir "$variant"
git -C "$repo" archive "$revision" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$variant"
crate=$variant/tests/proof/codec_benchmark
# Keep both peers on the same generated PK-32b measurement driver.
sed -i '/^fn sum(/,$d' "$crate/src/main.rs"
sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
    "$here/../repeated-extend-20261212/append.rs" >> "$crate/src/main.rs"
cat "$here/../repeated-copy-20261212/copy.rs" >> "$crate/src/main.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    ./"$variant.$mode" pbrs roundtrip 64 2
done
sha256sum "$crate/src/main.rs" "$variant.cpu" "$variant.alloc"
