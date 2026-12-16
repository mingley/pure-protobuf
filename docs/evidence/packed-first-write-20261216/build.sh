#!/usr/bin/env bash
# Link the same generated source and external dependencies to both variants.
set -euo pipefail
arm=$1
cache=${CACHE:-"$PWD/target/release/build"}
opts=(--edition=2024 -C opt-level=3 -C codegen-units=1 -C strip=debuginfo)
for dir in "$cache"/*/*/out; do opts+=(-L "dependency=$dir");done
# Host build dependencies are native objects. The consumer's Cargo profile
# emits LLVM bitcode for thin LTO.
lib() {
    local f first
    for f in "$cache"/"$1"/*/out/lib"$1"-*.rlib;do
        first=$(ar t "$f" | sed -n '/\.o$/p' | sed -n '1p')
        if ar p "$f" "$first" | python3 -B -c 'import sys;sys.exit(not sys.stdin.buffer.read().startswith(bytes.fromhex("4243c0de")))'; then
            echo "$f"
            return
        fi
    done
    echo "missing optimized library for $1" >&2
    exit 1
}
gen=("$cache"/pbrs-codec-proof/*/out/pbrs/codec_cases.rs)
export OUT_DIR=${gen[0]%/pbrs/codec_cases.rs}
paste=("$cache"/paste/*/out/libpaste-*.so)
rustc "${opts[@]}" --crate-name pbrs --crate-type rlib --cfg pbrs_std --cfg 'feature="std"' --cfg 'feature="json"' --cfg 'feature="text"' --cfg 'feature="reflect"' \
    --extern bytes="$(lib bytes)" --extern paste="${paste[0]}" --extern simdutf8="$(lib simdutf8)" --extern serde="$(lib serde)" --extern serde_json="$(lib serde_json)" \
    -o "lib$arm.rlib" src/src/lib.rs
prost=$(lib prost)
libc=$(lib libc)
json=$(lib serde_json)
compile() {
    local driver=$1 prefix=$2 mode=$3
    local extra=()
    if [[ $mode == alloc ]]; then extra+=(--cfg 'feature="allocations"');fi
    rustc "${opts[@]}" -C lto=thin --crate-name pbrs_codec_proof \
        --extern pbrs="lib$arm.rlib" --extern prost="$prost" --extern libc="$libc" \
        --extern serde_json="$json" "${extra[@]}" -o "$prefix.$mode" "$driver"
}
main=src/tests/proof/codec_benchmark/src/main.rs
compile "$main" "$arm" time
compile "$main" "$arm" alloc
compile mixed/driver.rs "mixed/$arm" cpu
compile mixed/driver.rs "mixed/$arm" alloc
sha256sum "$OUT_DIR"/{pbrs/codec_cases.rs,prost/cases.rs} "lib$arm.rlib" src/src/packed.rs \
    "$arm.time" "$arm.alloc" "$main" mixed/driver.rs "mixed/$arm.cpu" "mixed/$arm.alloc"
