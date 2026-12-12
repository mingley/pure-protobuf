#!/usr/bin/env bash
# Run from an empty directory with a checkout of the runtime revision.
set -euo pipefail
repo=${1:?path to checkout}
here=$(cd "$(dirname "$0")" && pwd)
revision=${2:-60816a5eb66db850cd66a906bd51d6052c62ca2d}
git -C "$repo" diff --quiet "$revision" -- src Cargo.toml Cargo.lock build.rs
manifest=$repo/Cargo.toml
target=$(cargo metadata --manifest-path "$manifest" --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
cargo build --manifest-path "$manifest" --locked --release -p pbrs --lib --bin protoc-gen-pbrs
echo 'syntax = "proto3"; message Id { int64 id = 1; }' > packet.proto
protoc --plugin=protoc-gen-pbrs="$target/release/protoc-gen-pbrs" --pbrs_out=. packet.proto
cp "${3:-$here/layout.rs}" layout.rs
# Use the same library, dependencies (including proc macros) and generated file.
args=()
while read -r dir; do
    args+=(-L "dependency=$dir")
done < <(find "$target/release" -name 'lib*' -type f -printf '%h\n' | sort -u)
for offset in 0 16 32 48; do
    address=$(printf '0x%x' "$((0x30000 + offset))")
    rustc --edition 2024 -O --extern "pbrs=$target/release/libpbrs.rlib" "${args[@]}" \
      -C link-arg="-Wl,--section-start=.text=$address" layout.rs -o "size-$offset"
done
