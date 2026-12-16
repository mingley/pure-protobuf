#!/usr/bin/env bash
# Build the existing Google-generated Batch probe against a single staged kernel.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?absolute scratch directory}
role=${2:?output label}
export CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1 PYTHONPATH="$out"
prior=docs/evidence/kernel-packed
if [[ $role = base ]]; then
    mkdir -p "$out/probe/src" "$out/arm"
    git archive c1637bccf34338f8907bb07937c2f8c1c10655c4 \
        Cargo.toml Cargo.lock build.rs README.md rustfmt.toml src proto vendor |
        tar -x -C "$out/arm"
    other=docs/evidence/kernel-upb-lifecycle-20261207/unknown-first
    sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$other/probe.lock" > "$out/probe/Cargo.lock"
    sed -n '/^fn cpu_ns()/,/^}/p' "$other/probe.rs" > "$out/probe/src/clock.rs"
    cp docs/evidence/kernel-clone-20261207/rust/meter.rs "$out/probe/src/"
    cp "$here/read.rs" "$out/probe/src/main.rs"
    sed -n '/^\[package\]/,/^TOML$/ { /^TOML$/!p; }' "$prior/replay.sh" > "$out/probe/Cargo.toml"
    sed -e 's/codec_pbrs::record_window/kernel_packed::record_window/g' \
        -e 's/first read of all counts in a parsed SX Large/fresh Batch parse and drop/' \
        docs/evidence/sx-record-counts/flame.py > "$out/frames.py"
    sed 's/("write", "size")/("read",)/' "$prior/instructions.py" > "$out/profile.py"
    protoc -I"$prior" --rust_out="$out/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
    sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$out/probe/src/packed.u.pb.rs" | tr -d '\n' > "$out/desc"
    python3 -B "$prior/cases.py" "$out/data"
fi
mkdir -p "$out/$role"
for name in time count; do
    flags=()
    if [[ $name = count ]]; then flags=(--features meter); fi
    cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" "${flags[@]}"
    cp "$out/target/release/kernel-packed" "$out/$role/$name"
done
python3 -B "$out/profile.py" "$out" "$role" > "$out/$role.jsonl"
