#!/usr/bin/env bash
# Run from an empty scratch directory with access to both pinned revisions.
set -euo pipefail
root=${1:?supply checkout path}
variant=${2:?supply base or candidate}
case "$variant" in base|candidate) ;; *) exit 2 ;; esac
here=$(cd "$(dirname "$0")" && pwd)
base=027d7e35c8d5ca98f003d5e2b68ae3d14fbbab50
candidate=a26e278584a7648c7475a3539d3267ef969fb0bd
mkdir "$variant"
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark | tar -x -C "$variant"
if [[ "$variant" == candidate ]]; then
    git -C "$root" archive "$candidate" src/repeated.rs src/packed.rs | tar -x -C "$variant"
fi
export CARGO_TARGET_DIR="${EXTEND_TARGET:-$PWD/target}" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
export CARGO_PROFILE_RELEASE_DEBUG=1
crate=$variant/tests/proof/codec_benchmark
# Preserve generated types, clock and counting allocator from the locked consumer.
sed -i '/^fn sum(/,$d' "$crate/src/main.rs"
cat "$here/append.rs" >> "$crate/src/main.rs"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --manifest-path "$crate/Cargo.toml" "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    ./"$variant.$mode" pbrs roundtrip 64 2
done
sha256sum "$variant/src/repeated.rs" "$variant/src/packed.rs" "$crate/src/main.rs" "$variant.cpu" "$variant.alloc"
