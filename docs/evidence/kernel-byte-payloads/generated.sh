#!/usr/bin/env bash
# Exercise the generated getters and checked-in numeric cases for each build.
set -euo pipefail
scratch=$(cd "$(dirname "$0")" && pwd)
d=${1:?temporary probe directory}
here=docs/evidence/kernel-empty-bytes
numeric=docs/evidence/kernel-packed-decode/varint/numbers
export CARGO_TARGET_DIR="$d/target" CARGO_BUILD_JOBS=1
for src in "$scratch/empty" "$here/closed" "$numeric"; do
    name=$(basename "$src")
    crate="$d/$name"
    mkdir -p "$crate/src"
    protoc -I"$(dirname "$src")" --rust_out="$crate/src" \
        --rust_opt=experimental-codegen=enabled,kernel=upb "$name.proto"
    cp "$src.rs" "$crate/src/main.rs"
    for file in Cargo.toml Cargo.lock; do
        sed "s/kernel-packed/kernel-$name/g" "$d/probe/$file" > "$crate/$file"
    done
    cargo run --release --locked --offline --manifest-path "$crate/Cargo.toml"
done
