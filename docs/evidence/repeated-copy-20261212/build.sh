#!/usr/bin/env bash
# Run in a scratch directory. Use the same locked consumer for both revisions.
set -euo pipefail
root=${1:?checkout}
variant=${2:?base or candidate}
here=$(cd "$(dirname "$0")" && pwd)
base=d2bf3f46cf0cb406d413265c7f86cdd8ac622090
case "$variant" in base|candidate) ;; *) exit 2 ;; esac
mkdir "$variant"
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$variant"
if [[ "$variant" == candidate ]]; then
    git -C "$root" archive 6b96ce610be38c7e3ae5afba3674b3851e842e60 src/repeated.rs src/lazy.rs | tar -x -C "$variant"
fi
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
crate=$variant/tests/proof/codec_benchmark
sed -i '/^fn sum(/,$d' "$crate/src/main.rs"
# Reuse the append probe clock and allow the same destination to be reused.
sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
    "$here/../repeated-extend-20261212/append.rs" >> "$crate/src/main.rs"
cat "$here/copy.rs" >> "$crate/src/main.rs"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    ./"$variant.$mode" pbrs roundtrip 64 2
done
sha256sum "$variant/src/repeated.rs" "$variant/src/lazy.rs" "$crate/src/main.rs" "$variant.cpu" "$variant.alloc"
