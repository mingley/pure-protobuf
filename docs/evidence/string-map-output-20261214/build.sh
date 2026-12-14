#!/usr/bin/env bash
# Start in the scratch directory built by packed-repeat-int32-20261214/build.sh old.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
label=$1
consumer=src/tests/proof/codec_benchmark
field="$consumer/src/bin/field.rs"
if [[ "$label" == base ]]; then
    schema=src/proto/codec_cases.proto
    sed -n '/^message Rpc32 {$/,/^}$/p' "$schema" |
        sed 's/message Rpc32/message High/;s/headers = 8;/headers = 16;/' > high.proto.inc
    grep -q 'headers = 16;' high.proto.inc
    cat high.proto.inc >> "$schema"
    sed -i 's/".cases.Rpc32.extra",/".cases.High.extra", ".cases.Rpc32.extra",/' "$consumer/build.rs"
    grep -q '^// Appended to the pinned' "$field"
    sed -i '/^\/\/ Appended to the pinned/,$d' "$field"
    cat "$here/maps.rs.inc" >> "$field"
    cp "$field" "$consumer/src/bin/mirror.rs"
fi
cmp "$field" "$consumer/src/bin/mirror.rs"
args=(--release --locked --manifest-path "$consumer/Cargo.toml" --bin field --bin mirror)
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
mkdir -p "$label"/{old,new}
for extension in time alloc;do
    if [[ $extension == alloc ]];then args+=(--features allocations);fi
    cargo build "${args[@]}"
    cp target/release/field "$label/old/field.$extension"
    cp target/release/mirror "$label/new/field.$extension"
done
cd "$label"
ln -s new/field.time new/field.alloc .
for bin in {old,new}/field.{time,alloc}; do
    "./$bin" check
    "./$bin" pbrs rpc sharehighlongreuse 4 1
    "./$bin" prost rpc sharehighlongreuse 4 1
done
