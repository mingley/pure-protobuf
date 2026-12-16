#!/usr/bin/env bash
# From the repository root. Verify by default. Supply "time" to collect pairs.
set -euo pipefail
: "${UPB_INCLUDE:?directory with upb/upb.h and third_party/utf8_range}"
: "${UPB_LIBRARY:?path to liblibupb.a}"
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
echo "Scratch results $work"
export CARGO_TARGET_DIR="$work/target" CARGO_BUILD_JOBS=1
mkdir -p "$work/arm" "$work/probe/src"
git archive 02bdb9dc225729ac5deb47cb9ce645f902c709a7 \
    Cargo.toml Cargo.lock build.rs README.md rustfmt.toml src proto vendor | tar -x -C "$work/arm"
git show 5c3928b4b32e64315ba9a011c748c9665ff92633:src/runtime/encode.rs >"$work/arm/src/runtime/encode.rs"

prior=docs/evidence/kernel-upb-lifecycle-20261207/unknown-first
sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$prior/probe.lock" >"$work/probe/Cargo.lock"
sed -n '/^fn cpu_ns()/,/^}/p' "$prior/probe.rs" >"$work/probe/src/clock.rs"
sed '/^fn main()/,$d' "$here/../probe.rs" >"$work/probe/src/main.rs"
cat "$here/write.rs" >>"$work/probe/src/main.rs"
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

[[ $(protoc --version) == "libprotoc 35.1" ]] || { echo "Use protoc 35.1" >&2; exit 1; }
protoc -I"$here/.." --rust_out="$work/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$work/probe/src/packed.u.pb.rs" | tr -d '\n' >"$work/desc"
gcc -O3 -std=c11 -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$here/peer.c" "$UPB_LIBRARY" -lm -o "$work/peer"
cargo build --release --locked --offline --manifest-path "$work/probe/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/kernel-packed" "$work/pbrs"

python3 -B "$here/../cases.py" "$work/data"
for input in "$work/data/"*; do
    "$work/peer" "$work/desc" "$input" 0
    "$work/pbrs" "$input" 0
done
echo "Both encoders passed all wire checks."
if [[ ${1:-verify} == time ]]; then
    taskset -c "${CPU:?choose a quiet CPU}" python3 -B "$here/peer.py" "$work" >"$work/peer.jsonl"
    python3 -B "$here/peer.py" --report "$work/peer.jsonl"
fi
