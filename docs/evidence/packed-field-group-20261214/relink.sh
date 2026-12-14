#!/usr/bin/env bash
# Rebuild the identical consumer under a second binary name.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
consumer=src/tests/proof/codec_benchmark
test -f old/field.time && test -f field.time
grep -Fq '.bytes([".cases.Rpc32.extra"])' "$consumer/build.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
test ! -e "$consumer/src/bin/mirror.rs"
cp "$consumer/src/bin/"{field,mirror}.rs
for build in old new; do
    key=base
    if [[ $build == new ]]; then key=revision; fi
    sha=$(sed -n "s/^$key=//p" "$here/build.sh")
    git -C "$repo" show "$sha:src/packed.rs" > src/src/packed.rs
    cargo build --locked --release --manifest-path "$consumer/Cargo.toml" --bin mirror
    cp target/release/mirror "$build.mirror"
    "./$build.mirror" check
done
