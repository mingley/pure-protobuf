#!/usr/bin/env bash
# Run on an idle Linux machine. The two CPU pairs must be disjoint.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
driver="$here/../admission-queue/indexed"
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
out=$(mktemp -d)
echo "Results in $out"
exec 9>"$PBRS_BENCH_LOCK"
if [[ ${1:-load} == readers ]]; then
    for rev in 59e0a7fbbc7ba50cab7cb604561819f8017e9349 c27ce80824537db8d4d4dcef3b2db0de61323775 \
               5d12167184171a111e77c948b207bbd46537c9e3 33911a8284fb4f13cbba8cd050867b488ac0d873 \
               f47e63c3aa079dd40aa2d5027a315faba742595c 2b7612f84f4e2b09908b0a0032a04520285e899c \
               9561e10120e3a81f6d4b37bf705421830df9aaa3; do
        git worktree add --detach "$out/test" "$rev"
        (
            cd "$out/test"
            flock 9
            export CARGO_TARGET_DIR="$out/target"
            touch pbrs-grpc/src/h2_backend/proto/{connection.rs,streams/counts.rs}
            cargo test --locked -p pbrs-grpc --lib --no-run --message-format=json >"$out/build.jsonl"
            bin=$(python3 -B -c 'import json,sys
items = [json.loads(line) for line in sys.stdin]
[test] = [o["executable"] for o in items if o.get("executable") and o["profile"]["test"]]
print(test)' <"$out/build.jsonl")
            if [[ $rev == 2b7612f8* ]]; then
                status=0
                "$bin" reader_turn_does_not_block_shutdown >"$out/stall.log" 2>&1 || status=$?
                [[ $status == 101 ]]
                grep '1 failed' "$out/stall.log"
                flock -u 9
                exit 0
            fi
            if [[ $rev == 9561e101* ]]; then
                "$bin" reader_turn_does_not_block_shutdown | tee "$out/resumed.log"
            fi
            for _ in {1..25}; do
                status=0
                "$bin" --test-threads=1 two_reply_burst >>"$out/$rev.log" 2>&1 || status=$?
                if ((status != 0)) && [[ $rev != 59e0a7fb* || $status != 101 ]]; then
                    tail -20 "$out/$rev.log"
                    exit 1
                fi
            done
            n=0
            case "$rev" in
                5d121671*) n=100 ;;
                33911a82*|9561e101*) n=1100 ;;
            esac
            for mode in pinned normal; do
                pin=()
                if [[ $mode == pinned ]]; then pin=(taskset -c 2); fi
                for ((i=0; i<n; ++i)); do
                    status=0
                    "${pin[@]}" "$bin" two_reply_burst --test-threads=5 >>"$out/$rev-$mode.log" 2>&1 || status=$?
                    if ((status != 0)) && [[ $rev != 5d121671* || $status != 101 ]]; then
                        tail -20 "$out/$rev-$mode.log"
                        exit 1
                    fi
                done
            done
            flock -u 9
        )
        git worktree remove "$out/test"
    done
    exit 0
fi
flock -s 9
before=eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545
candidate=9561e10120e3a81f6d4b37bf705421830df9aaa3
if [[ ${1:-load} == single ]]; then candidate=5d12167184171a111e77c948b207bbd46537c9e3; fi
for label in before candidate; do
    tree="$out/$label-src"
    git worktree add --detach "$tree" "${!label}"
    touch "$tree"/pbrs-grpc/src/h2_backend/proto/{connection.rs,streams/counts.rs} "$tree/rpc-bench/src/main.rs"
    cargo build --release --locked --target-dir "$out/target" --manifest-path "$tree/rpc-bench/Cargo.toml" 2>&1 | tee "$out/$label.log"
    grep -F 'Compiling pbrs-grpc ' "$out/$label.log"
    grep -F 'Compiling pbrs-rpc-bench ' "$out/$label.log"
    cp "$out/target/release/rpc-bench" "$out/$label"
    git worktree remove "$tree"
done
sha256sum "$out/before" "$out/candidate"
flock -u 9
server=${SERVER_CPUS:-0,1}
client=${CLIENT_CPUS:-2,3}
python3 -B "$driver/load.py" "$out/before" "$out/candidate" "$out/blocks" --server-cpus "$server" --client-cpus "$client"
python3 -B "$driver/compare.py" "$out/blocks" "$out" | sed 's/indexed/candidate/g' | tee "$out/cases.md"
python3 -B "$driver/saturation.py" "$out/trace.jsonl.gz" --before "$out/before" --indexed "$out/candidate" \
    --server-cpus "$server" --client-cpus "$client" | sed 's/indexed/candidate/g' | tee "$out/trace.md"
if [[ ${1:-load} == single ]]; then exit 0; fi
flock 9
for codec in prost pbrs; do
    python3 -B bench/rpc.py "$out/candidate" "$out/$codec" --before "$out/before" --native-codec "$codec" --blocks 6 --cpus "$server" "$client" --warmup-rpcs 8
    python3 -B bench/tables.py rpc "$out/$codec/samples.csv" --blocks 6 --check-runs | tee "$out/$codec.md"
    python3 -B "$here/../rates.py" "$out/$codec/samples.csv" | tee "$out/$codec-rates.md"
done
for codec in prost pbrs; do
    dir="$out/uploads-$codec"
    python3 -B bench/rpc.py "$out/candidate" "$dir" --before "$out/before" --native-codec "$codec" \
        --blocks 8 --cpus "$server" "$client" --warmup-rpcs 64 --uploads 8 --calls 65536
    python3 -B bench/tables.py rpc "$dir/samples.csv" --uploads 8 --blocks 8 --check-runs | tee "$dir.md"
done
python3 -B "$here/usage.py" "$out" > "$out/client-usage.csv"
