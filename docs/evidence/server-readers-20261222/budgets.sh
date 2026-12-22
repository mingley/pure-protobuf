#!/usr/bin/env bash
# From the root, pass a fresh absolute path on Linux with CPUs 0–3 available.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?choose a new absolute output path}
[[ "$out" == /* && ! -e "$out" ]]
mkdir -p "$out"
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$out/build"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
exec 9>"$PBRS_BENCH_LOCK"
flock -s 9
git worktree add --detach "$out/bench" 9683cad9a272d0b605d0118d0d650715940e73b7
(cd "$out/bench" && cargo build --locked --release --manifest-path rpc-bench/Cargo.toml)
flock -u 9
python3 -B "$here/request.py" "$out/build/release/rpc-bench" | tee "$out/request.txt"
python3 -B "$here/budgets.py" "$out/windows" --binary "$out/build/release/rpc-bench"
python3 -B "$here/budgets.py" "$out/windows" --archive "$out/budgets.jsonl.gz" > "$out/budgets.md"
python3 -B "$here/budgets.py" "$out/budgets.jsonl.gz" | cmp - "$out/budgets.md"
