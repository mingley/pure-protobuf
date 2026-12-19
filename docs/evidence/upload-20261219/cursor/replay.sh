#!/usr/bin/env bash
# Run from a pure-protobuf checkout. Supply the complete 3d7b081a kernel reference.
set -euo pipefail
out=${1:?new absolute output directory}
ref=${2:?absolute reference directory}
: "${LOCK:?benchmark lock path}"
: "${CARGO_TARGET_DIR:?shared release build directory}"
here=$(cd "$(dirname "$0")" && pwd)
source_rev=a09e3196e546dd8dd343f989fb6e71361b9bea5a
shipping_rev=3d7b081a2875b8d0c5a945ed710df6961032a6d3
[[ $out == /* && ! -e $out && $ref == /* ]]
[[ $(head -1 "$ref/versions.txt") == "$shipping_rev" ]]
[[ $(tail -1 "$ref/versions.txt") == 94a5e8b813bac9bb33f4ffdcc0e353599e367a85 ]]
git diff --exit-code "$source_rev" "$shipping_rev" -- Cargo.toml Cargo.lock build.rs src proto vendor scripts/prepare-rust-out.rs bench/kernel
mkdir -p "$out/tree"
git archive "$source_rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor scripts/prepare-rust-out.rs bench/kernel bench/corpora/payloads | tar -x -C "$out/tree"
bash "$here/build.sh" "$out" "$ref" before
git -C "$out/tree" apply --no-index "$here/cursor.patch"
bash "$here/build.sh" "$out" "$ref" cursor
flock "$LOCK" taskset -c 3 python3 -B "$here/screen.py" "$out" "$ref" > "$out/screen.log"
python3 -B "$here/paired.py" "$out" > "$out/paired.csv"
