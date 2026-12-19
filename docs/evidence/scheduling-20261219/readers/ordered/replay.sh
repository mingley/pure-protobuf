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
exec 9>"$PBRS_BENCH_LOCK"
flock 9
for label in before ordered; do
    tree="$out/$label-src"
    git worktree add --detach "$tree" "$base"
    if [[ $label == ordered ]]; then
        git -C "$tree" apply "$here/trial.patch"
        (cd "$tree" && cargo test --locked -p pbrs-grpc --lib -- --test-threads=1) 2>&1 | tee "$out/tests.log"
    fi
    touch "$tree"/pbrs-grpc/src/lib.rs "$tree"/rpc-bench/src/main.rs
    cargo build --release --locked --target-dir "$out/target" --manifest-path "$tree/rpc-bench/Cargo.toml" 2>&1 | tee "$out/$label.log"
    grep -F 'Compiling pbrs-grpc ' "$out/$label.log"
    grep -F 'Compiling pbrs-rpc-bench ' "$out/$label.log"
    cp "$out/target/release/rpc-bench" "$out/$label"
done
sha256sum "$out/before" "$out/ordered"
python3 -B "$here/memory.py" "$driver" "$out/storage" "$out/before-src" "$out/ordered-src" | tee "$out/allocations.csv"
git -C "$out/ordered-src" apply -R "$here/trial.patch"
git worktree remove "$out/ordered-src"
git worktree remove "$out/before-src"
flock -u 9
python3 -B "$driver/load.py" "$out/before" "$out/ordered" "$out/blocks" \
  --server-cpus "${SERVER_CPUS:-0,1}" --client-cpus "${CLIENT_CPUS:-2,3}"
python3 -B "$driver/compare.py" "$out/blocks" "$out" | sed 's/indexed/ordered/g' | tee "$out/cases.md"
