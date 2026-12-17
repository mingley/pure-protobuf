#!/usr/bin/env bash
# Requires the first generated parse build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?results directory}
src="$out/first/parse"
d="$out/fused"
[[ $d == /* && ! -e $d ]]
mkdir -p "$d/arm" "$d/probe/src"
export CARGO_TARGET_DIR="$d/target" CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true
cp "$src/probe"/Cargo.* "$d/probe/"
bytes=docs/evidence/kernel-byte-headers
protoc -I"$bytes/donor" --rust_out="$d/probe/src" \
    --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -e '/^fn main()/,$d' -e 's/FnOnce() -> Batch/FnOnce() -> Outer/' \
    docs/evidence/kernel-byte-payloads/heap.rs > "$d/probe/src/main.rs"
cat docs/evidence/kernel-distinct-payloads/fused.rs >> "$d/probe/src/main.rs"
for arm in base fast; do
    revision=$(sed -n 's/^before=//p' "$here/replay.sh")
    if [[ $arm == fast ]]; then revision=$(sed -n 's/^after=//p' "$here/replay.sh"); fi
    git archive "$revision" Cargo.toml Cargo.lock build.rs README.md rustfmt.toml src proto vendor | tar -x -C "$d/arm"
    touch "$d/arm/src/runtime/"{arena,layout,decode}.rs
    cargo build --locked --offline --release --manifest-path "$d/probe/Cargo.toml"
    cp "$d/target/release/kernel-packed" "$d/$arm"
    for name in unique8 unique256 unique1024 split1024 draw16 labels16 pairs1024 draw32; do
        for prefix in 0 4 16 64 256; do
            for n in 1 2 8 32; do
                row=$("$d/$arm" "$src/extras/data/$name" "$prefix" "$n")
                echo "$name $prefix $n $row"
            done
        done
    done > "$d/$arm.heap"
done
(cd "$d" && sha256sum base fast > pins.sha256)
