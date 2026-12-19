#!/usr/bin/env bash
# Run at repository root. Keep the trial out of the production tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
driver="$here/../../admission-queue/indexed"
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
out=$(mktemp -d)
echo "Results in $out"
base=9561e10120e3a81f6d4b37bf705421830df9aaa3
arm=ordered
patches=$here
if [[ ${1:-} == probes ]]; then
    arm=probe
    patches="$here/../probes"
    base=af464c0e96ca2694a07047598ed11332a4ed2df5
elif [[ ${1:-} == challenge ]]; then
    arm=challenge
    patches="$here/../challenge"
    base=6d02173e8429da98837f8d8410b2c161e6b2b9ea
fi
exec 9>"$PBRS_BENCH_LOCK"
flock 9
for label in before "$arm"; do
    tree="$out/$label-src"
    git worktree add --detach "$tree" "$base"
    if [[ $label == "$arm" ]]; then
        git -C "$tree" apply "$patches/trial.patch"
        (cd "$tree" && cargo test --locked -p pbrs-grpc --lib -- --test-threads=1) 2>&1 | tee "$out/tests.log"
    fi
    touch "$tree"/pbrs-grpc/src/lib.rs "$tree"/rpc-bench/src/main.rs
    cargo build --release --locked --target-dir "$out/target" --manifest-path "$tree/rpc-bench/Cargo.toml" 2>&1 | tee "$out/$label.log"
    grep -F 'Compiling pbrs-grpc ' "$out/$label.log"
    grep -F 'Compiling pbrs-rpc-bench ' "$out/$label.log"
    cp "$out/target/release/rpc-bench" "$out/$label"
done
sha256sum "$out/before" "$out/$arm"
python3 -B "$here/memory.py" "$driver" "$out/storage" "$out/before-src" "$out/$arm-src" | tee "$out/allocations.csv"
if [[ $arm == probe ]]; then
    git -C "$out/$arm-src" apply "$patches/repeated.patch"
    (cd "$out/$arm-src" && cargo test --locked -p pbrs-grpc --lib -- \
        admission_turn_repeated_overtaking_schedule --test-threads=1) 2>&1 | tee "$out/repeated.log"
    grep -q "1 passed" "$out/repeated.log"
    git -C "$out/$arm-src" apply -R "$patches/repeated.patch"
elif [[ $arm == challenge ]]; then
    for step in stalls overtake; do
        git -C "$out/$arm-src" apply "$patches/$step.patch"
        (cd "$out/$arm-src" && cargo test --locked -p pbrs-grpc --lib -- \
            --test-threads=1) 2>&1 | tee "$out/$step.log"
    done
    grep -q "admission_turn_repeated_overtaking_after_driver_challenge ... ok" "$out/overtake.log"
    for step in overtake stalls; do
        git -C "$out/$arm-src" apply -R "$patches/$step.patch"
    done
fi
git -C "$out/$arm-src" apply -R "$patches/trial.patch"
git worktree remove "$out/$arm-src"
git worktree remove "$out/before-src"
flock -u 9
python3 -B "$driver/load.py" "$out/before" "$out/$arm" "$out/blocks" \
  --server-cpus "${SERVER_CPUS:-0,1}" --client-cpus "${CLIENT_CPUS:-2,3}"
python3 -B "$driver/compare.py" "$out/blocks" "$out" | sed "s/indexed/$arm/g" | tee "$out/cases.md"
sed -i "s/,indexed,/,$arm,/g" "$out/calls.csv"
