#!/usr/bin/env bash
# Compile an external consumer against both archived test builds. No network RPCs.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
case ${1:-logging} in
    logging)
        before=74cf20d98a0b73cc6e908e2cca68d00e6cb09f8e
        after=c7b6ecadbec1e5a72b754a2aacdbf1c243fe7d49
        suite=telemetry
        ;;
    decoder)
        before=93061992adec57f6695346632d82168f22e95f65
        after=d5914f32a413d42d3ba2845b21719442bb3fc70f
        suite=streaming_final_status
        ;;
    *) echo "Usage: bash $0 [logging|decoder]" >&2; exit 2 ;;
esac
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
    if [[ $suite == streaming_final_status && $side == before ]]; then
        # Run the same new test cases on the unmodified previous runtime.
        git -C "$repo" show "$after:pbrs-grpc/tests/$suite.rs" > "$dir/pbrs-grpc/tests/$suite.rs"
    fi
    (cd "$dir" && CARGO_TARGET_DIR="$dir/target" cargo test --locked -p pbrs-grpc \
        --test "$suite" --no-run --message-format=json) > "$work/$side.jsonl"
    if [[ $suite == streaming_final_status ]]; then
        log="$work/$side-tests.log"
        result=0
        (cd "$dir" && CARGO_TARGET_DIR="$dir/target" cargo test --locked -p pbrs-grpc \
            --test "$suite" decoder_cancel) > "$log" 2>&1 || result=$?
        cat "$log"
        if [[ $side == before ]]; then
            test "$result" -ne 0
            grep -Fq 'test result: FAILED. 2 passed; 3 failed' "$log"
            for name in unary_decoder_cancel client_streaming_decoder_cancel direct_decoder_cancel_without_a_retry_policy; do
                grep -Fqx "test $name ... FAILED" "$log"
            done
        else
            test "$result" -eq 0
            grep -Fq 'test result: ok. 5 passed' "$log"
        fi
    fi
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
if [[ $suite == telemetry ]]; then
    diff -u "$work/before.txt" "$work/after.txt"
fi
