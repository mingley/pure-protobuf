#!/usr/bin/env bash
# Start in the scratch directory built by the previous study's build.sh old.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
consumer=src/tests/proof/codec_benchmark
field="$consumer/src/bin/field.rs"
grep -q '"first" | "again"' "$field"
if grep -q '"raw" | "reuse"' "$field"; then exit 1; fi
sed -i -e '/^    match mode {$/r '"$here/stages.rs.inc" \
    -e '/^    push: impl Fn(\&mut M),$/a\    size: impl Fn(\&M) -> usize,\n    encode: impl Fn(\&M, \&mut Vec<u8>),\n    raw: impl Fn(\&M, \&mut Vec<u8>),' \
    -e '/^                    |m| m.ids_mut().push(99),$/a\                    |m| m.serialized_len(),\n                    |m, out| m.encode(out).unwrap(),\n                    |m, out| m.write_to(out),' \
    -e '/^                    |m| m.ids.push(99),$/a\                    |m| m.encoded_len(),\n                    |m, out| m.encode(out).unwrap(),\n                    |m, out| m.encode_raw(out),' \
    -e '/^        rpc.headers.insert/i\        if !strip(\&mut mode, "nomap") {' \
    -e '/^        rpc.headers.insert/a\        }' "$field"
cp "$field" "$consumer/src/bin/mirror.rs"
args=(--release --locked --manifest-path "$consumer/Cargo.toml" --bin field --bin mirror)
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
mkdir -p stages/old stages/new
for extension in time alloc; do
    if [[ $extension == alloc ]]; then args+=(--features allocations); fi
    cargo build "${args[@]}"
    cp target/release/field "stages/old/field.$extension"
    cp target/release/mirror "stages/new/field.$extension"
done
cd stages
ln -s new/field.time new/field.alloc .
for exe in {old,new}/field.{time,alloc}; do
    "./$exe" check
    "./$exe" live | diff -u "$here/../packed-byte-sibling-20261214/owners.txt" -
done
