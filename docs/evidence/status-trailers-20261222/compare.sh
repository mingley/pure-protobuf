#!/usr/bin/env bash
# Run at the repository root on Linux with CPUs 0–3 available.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
driver="$here/../registration-20261220"
out=${1:?choose a fresh absolute path}
[[ "$out" == /* && ! -e "$out" ]]
mkdir -p "$out"
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$out/build"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
exec 9>"$PBRS_BENCH_LOCK"
flock -s 9
for arm in before after; do
    if [[ $arm == before ]]; then
        rev=44a9faae56fb6ea95b30c313eb685698d9f66859
    else
        rev=$(head -n1 "$here/focused.txt")
    fi
    git worktree add --detach "$out/$arm" "$rev"
    (cd "$out/$arm" && cargo build --locked --release --manifest-path rpc-bench/Cargo.toml)
    cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm.bin"
done
flock -u 9
python3 -B "$driver/load.py" "$out/before.bin" "$out/after.bin" "$out/results" --servers
python3 -B "$driver/report.py" "$out/results" --archive "$out/samples.jsonl.gz" > "$out/cases.md"
python3 -B "$driver/report.py" "$out/samples.jsonl.gz" | cmp - "$out/cases.md"
