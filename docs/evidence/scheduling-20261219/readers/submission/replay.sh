#!/usr/bin/env bash
# Run at the repository root using an unused absolute output directory.
set -euo pipefail
out=${1:?new output directory}
[[ $out = /* && ! -e $out ]]
dir=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock 9
git archive 353b28fc32ee77022d7f00cb2420cb8a1ca40ec6 | tar -x -C "$out"
cd "$out"
export CARGO_INCREMENTAL=0
for stage in trial driver; do
    patch -p1 --fuzz=0 --batch < "$dir/$stage.patch"
    if [[ $stage == driver ]]; then
        export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
    fi
    cargo test --locked -p pbrs-grpc --lib --no-run
    timeout 60 cargo test --locked -p pbrs-grpc --lib owned_ -- --test-threads=1
    timeout 180 cargo test --locked -p pbrs-grpc --lib -- --test-threads=1
done
