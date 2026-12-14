#!/usr/bin/env bash
# Run after build.sh old. Use two links of each policy and the same runtime.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=e149ba3d84318c38626c8dc6f9aef7669f4a2a7d
for file in packed lazy wire; do
    git -C "$here" show "$base:src/$file.rs" | cmp - "src/src/$file.rs"
done
consumer=src/tests/proof/codec_benchmark
field="$consumer/src/bin/field.rs"
grep -q '"first" | "again"' "$field"
if grep -q '"reuse" | "reserve"' "$field"; then exit 1; fi
sed -i -e '/^    match mode {$/r '"$here/reuse.rs.inc" \
    -e '/^    push: impl Fn(\&mut M),$/a\    size: impl Fn(\&M) -> usize,\n    encode: impl Fn(\&M, \&mut Vec<u8>),' \
    -e '/^                    |m| m.ids_mut().push(99),$/a\                    |m| m.serialized_len(),\n                    |m, out| m.encode(out).unwrap(),' \
    -e '/^                    |m| m.ids.push(99),$/a\                    |m| m.encoded_len(),\n                    |m, out| m.encode(out).unwrap(),' "$field"
cp "$field" "$consumer/src/bin/mirror.rs"
args=(--release --locked --manifest-path "$consumer/Cargo.toml" --bin field --bin mirror)
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
mkdir -p reuse/old reuse/new
for extension in time alloc; do
    if [[ $extension == alloc ]]; then args+=(--features allocations); fi
    cargo build "${args[@]}"
    cp target/release/field "reuse/old/field.$extension"
    cp target/release/mirror "reuse/new/field.$extension"
done
cd reuse
ln -s new/field.time new/field.alloc .
for exe in {old,new}/field.{time,alloc}; do
    "./$exe" check
    "./$exe" live | diff -u "$here/../packed-byte-sibling-20261214/owners.txt" -
done
for link in old new; do
    (cd "$link" && python3 -B "$here/reuse.py" collect --profile)
done
