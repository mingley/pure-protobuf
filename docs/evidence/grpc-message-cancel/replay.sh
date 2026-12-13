#!/usr/bin/env bash
# Compile an external consumer against both archived test builds. No network RPCs.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
before=74cf20d98a0b73cc6e908e2cca68d00e6cb09f8e
after=c7b6ecadbec1e5a72b754a2aacdbf1c243fe7d49
work=$(mktemp -d)
echo "Working directory $work"
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
for side in before after; do
    dir="$work/$side"
    mkdir "$dir"
    git -C "$repo" archive "${!side}" Cargo.toml Cargo.lock README.md build.rs src \
        examples protobuf-tonic pbrs-grpc vendor/google/conformance_fds.bin \
        docs/evidence/reflection-person-20261207/pool-reuse/meter.rs | tar -x -C "$dir"
    echo "$side ${!side}"
    (cd "$dir" && CARGO_TARGET_DIR="$dir/target" cargo test --locked -p pbrs-grpc \
        --test telemetry --no-run --message-format=json) > "$work/$side.jsonl"
    lib=$(python3 - "$work/$side.jsonl" <<'PYTHON'
import json
import sys
lib, = (file for line in open(sys.argv[1]) if (entry := json.loads(line)).get("target", {}).get("name") == "pbrs_grpc"
        for file in entry["filenames"] if file.endswith(".rlib"))
print(lib)
PYTHON
    )
    paths=(-L "dependency=$dir/target/debug/deps")
    for out in "$dir/target/debug/build/"*/*/out; do
        if test -d "$out"; then paths+=(-L "dependency=$out"); fi
    done
    rustc --edition 2024 "${paths[@]}" --extern pbrs_grpc="$lib" \
        "$study/construct.rs" -o "$dir/construct"
    "$dir/construct" | tee "$work/$side.txt"
    test "$(wc -l < "$work/$side.txt")" = 4
done
diff -u "$work/before.txt" "$work/after.txt"
