#!/usr/bin/env bash
# Run after both original builds, in the same scratch directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=5fbd98ff32b66c64c3a52660b8d5416ecbb9f835
head=60582a246dedfb2fcc6d9129f1c481bc9430059a
consumer=src/tests/proof/codec_benchmark
test -x old/field.time
test -x new/field.time
mkdir phases

# Keep the generated schema, peers and ownership controls from PK-04aq.
field="$consumer/src/bin/field.rs"
test "$(grep -c '^    match mode {$' "$field")" = 1
# Allow the same populated fixture for the wire-equivalent Selected type.
test "$(grep -c '^        assert_eq!(shape, "rpc");$' "$field")" = 1
sed -i '/^        assert_eq!(shape, "rpc");$/d' "$field"
sed -i '/^    match mode {$/r '"$here/writes.rs.inc" "$field"
cp "$field" "$consumer/src/bin/mirror.rs"

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
args=(--locked --release --manifest-path "$consumer/Cargo.toml")
for name in old new; do
    rev=$base
    if [[ $name == new ]]; then rev=$head; fi
    git -C "$repo" show "$rev:src/packed.rs" > src/src/packed.rs
    out=phases/$name
    mkdir "$out"
    cargo build "${args[@]}" --bin field --bin mirror
    cp target/release/field "$out/field.time"
    cp target/release/mirror "$out/mirror"
    cargo build "${args[@]}" --bin field --features allocations
    cp target/release/field "$out/field.alloc"
    for exe in field.time mirror field.alloc; do
        "$out/$exe" check
        "$out/$exe" live | diff -u "$here/../packed-byte-sibling-20261214/owners.txt" -
    done
done
ln -s new/field.time phases/field.time
ln -s new/field.alloc phases/field.alloc
