#!/usr/bin/env bash
set -euo pipefail
out=${1:?new absolute output directory}
[[ $out = /* && ! -e $out ]]
dir=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock 9
git archive f44e0001c185620167207da87e27adaa25207694 | tar -x -C "$out"
cd "$out"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
args=(--locked -p pbrs-grpc --lib)
patch -p1 --batch --fuzz=0 < "$dir/regression.patch"
cargo test "${args[@]}" --no-run
status=0
timeout 60 cargo test "${args[@]}" waker_clone -- --test-threads=1 > "$out/red.log" 2>&1 || status=$?
[[ $status == 101 ]]
grep -F 'waker cloned under the stream mutex' "$out/red.log"
grep -F '2 passed; 1 failed' "$out/red.log"
patch -p1 --batch --fuzz=0 < "$dir/response.patch"
cargo test "${args[@]}" --no-run
timeout 60 cargo test "${args[@]}" waker_clone -- --test-threads=1
timeout 180 cargo test "${args[@]}" -- --test-threads=1
