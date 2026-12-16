#!/usr/bin/env bash
# From the repository root, set UPB_INCLUDE, UPB_LIBRARY, and CPU.
# Base and candidate run sequentially from a single identical build path.
set -euo pipefail
: "${UPB_INCLUDE:?path containing upb/upb.h and third_party/utf8_range}"
: "${UPB_LIBRARY:?path to liblibupb.a}"
: "${CPU:?isolated logical CPU}"
src=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
mode=${1:-normal}
if [[ $mode = --controls ]]; then
    sed '/^fn main()/,$d' "$src/probe.rs" >"$work/intro.rs"
fi
echo "Scratch results: $work"
export CARGO_TARGET_DIR="$work/target" CARGO_BUILD_JOBS=1
ref=02bdb9dc225729ac5deb47cb9ce645f902c709a7
prior=docs/evidence/kernel-upb-lifecycle-20261207/unknown-first
mkdir -p "$work/probe/src" "$work/arm"
git archive "$ref" Cargo.toml Cargo.lock build.rs README.md rustfmt.toml src proto vendor |
    tar -x -C "$work/arm"
sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$prior/probe.lock" >"$work/probe/Cargo.lock"
sed -n '/^fn cpu_ns()/,/^}/p' "$prior/probe.rs" >"$work/probe/src/clock.rs"
cp docs/evidence/kernel-clone-20261207/rust/meter.rs "$work/probe/src/"
cp "$src/probe.rs" "$work/probe/src/main.rs"
cat >"$work/probe/Cargo.toml" <<'TOML'
[package]
name="kernel-packed"
version="0.0.0"
edition="2021"
publish=false

[workspace]
[features]
meter=[]
[dependencies]
protobuf={package="pbrs",path="../arm",default-features=false}
TOML
sed -e 's/codec_pbrs::record_window/kernel_packed::record_window/g' \
    -e 's/first read of all counts in a parsed SX Large/parsed protobuf Batch/' \
    -e 's/8 fresh messages/8 operations/' docs/evidence/sx-record-counts/flame.py >"$work/frames.py"
export PYTHONPATH="$work"
protoc -I"$src" --rust_out="$work/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$work/probe/src/packed.u.pb.rs" | tr -d '\n' >"$work/desc"
gcc -O3 -std=c11 -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" "$src/peer.c" "$UPB_LIBRARY" -lm -o "$work/peer"
python3 -B "$src/cases.py" "$work/data"
for f in "$work/data/"*;do "$work/peer" "$work/desc" "$f"; done
for role in base final; do
    if [[ $role = final ]]; then cp src/runtime/encode.rs "$work/arm/src/runtime/"; fi
    mkdir "$work/$role"
    if [[ $mode = --controls ]]; then
        cat "$work/intro.rs" "$src/control.rs" >"$work/probe/src/main.rs"
        cargo build --release --locked --offline --manifest-path "$work/probe/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$work/$role/control"
        continue
    fi
    for name in time count; do
        flags=()
        if [[ $name = count ]]; then flags=(--features meter); fi
        cargo build --release --locked --offline --manifest-path "$work/probe/Cargo.toml" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/kernel-packed" "$work/$role/$name"
    done
    python3 -B "$src/instructions.py" "$work" "$role" >"$work/$role.jsonl"
done
if [[ $mode = --controls ]]; then
    taskset -c "$CPU" python3 -B "$src/control.py" "$work" >"$work/controls.jsonl"
    exit
fi
python3 -B "$src/check.py" "$work"
taskset -c "$CPU" python3 -B "$src/timing.py" "$work" final 8 >"$work/timing.jsonl"
python3 -B "$src/summary.py" "$work" >"$work/summary.jsonl"
