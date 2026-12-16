#!/usr/bin/env bash
# Additional generated controls. Requires the first parse build, no timing.
set -euo pipefail
out=${1:?absolute results directory}
d="$out/ownership"
src="$out/first/parse"
here=$(cd "$(dirname "$0")" && pwd)
bytes=docs/evidence/kernel-byte-headers
packed=docs/evidence/kernel-packed
reader=docs/evidence/kernel-packed-decode
[[ $out == /* && ! -e $d ]]
mkdir -p "$d/arm" "$d/probe/src"
export CARGO_TARGET_DIR="$d/target" CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true
cp "$src/probe"/Cargo.* "$d/probe/"
cp "$src/probe/src"/{meter,clock}.rs "$d/probe/src/"
git archive eaf949585894c93a9e59e15edda4955ecea49b23 \
    Cargo.toml Cargo.lock build.rs README.md rustfmt.toml src proto vendor | tar -x -C "$d/arm"
for arm in base fast; do
    mkdir "$d/$arm"
    if [[ $arm == fast ]]; then
        git archive 71f38e33caa9ab9cc59b5afba00555ca46a9d744 src/runtime | tar -x -C "$d/arm"
        diff -qr "$d/arm/src/runtime" "$src/arm/src/runtime"
        touch "$d/arm/src/runtime/decode.rs"
    fi
    protoc -I"$bytes/donor" --rust_out="$d/probe/src" \
        --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
    sed -e '/^fn main()/,$d' -e 's/FnOnce() -> Batch/FnOnce() -> Outer/' "$here/heap.rs" > "$d/probe/src/main.rs"
    cat "$bytes/donor/main.rs" >> "$d/probe/src/main.rs"
    cargo build --locked --offline --release --manifest-path "$d/probe/Cargo.toml"
    cp "$d/target/release/kernel-packed" "$d/$arm/donor"
    for name in b1-0 b2-0 b16-0 b1-8 b2-8 b3-8 b8-8 labels1 s1-12 b1024-8 labels16 unique1024; do
        file="$src/bytes/data/$name"
        if [[ ! -f $file ]]; then file="$src/extras/data/$name"; fi
        for n in 1 2 4 8 64 256; do
            counts=$("$d/$arm/donor" "$file" "$n")
            echo "$name $n $counts"
        done
    done > "$d/$arm.heap"
    protoc -I"$packed" --rust_out="$d/probe/src" \
        --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$reader/read.rs" > "$d/probe/src/main.rs"
    cargo build --locked --offline --release --manifest-path "$d/probe/Cargo.toml" --features meter
    cp "$d/target/release/kernel-packed" "$d/$arm/split"
done
python3 -B "$reader/split.py" "$d" > "$d/split.txt"
(cd "$d" && sha256sum {base,fast}/{donor,split} > pins.sha256)
