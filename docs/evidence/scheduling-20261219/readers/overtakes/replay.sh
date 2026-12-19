#!/usr/bin/env bash
# Run from the root of a current checkout on an idle Linux host.
set -euo pipefail
root=$(cd "$(dirname "$0")" && pwd)
export PBRS_BENCH_LOCK=${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
out=$(mktemp -d)
echo "Results in $out"
base=eb064ec5dfc2ae00b1d8ea7d8d05531a85e50545
python3 -B "$root/admission_trace.py" --self-test
exec 9>"$PBRS_BENCH_LOCK"
flock -s 9
git worktree add --detach "$out/src" "$base"
build() {
    local name=$1
    shift
    cargo build --release --locked --target-dir "$out/target" \
        --manifest-path "$out/src/rpc-bench/Cargo.toml" "$@"
    cp "$out/target/release/rpc-bench" "$out/$name"
}
build before
git -C "$out/src" apply "$root/probe.patch"
build probe --features admission-trace
git -C "$out/src" apply -R "$root/probe.patch"
git worktree remove "$out/src"
sha256sum "$out/before" "$out/probe"
flock -u 9
python3 -B "$root/run.py" "$out/before" "$out/probe" "$out/records" \
    --server-cpus "${SERVER_CPUS:-0,1}" --client-cpus "${CLIENT_CPUS:-2,3}"
flock 9
python3 -B "$root/summary.py" "$out/records" --save "$out/summary.jsonl.gz" | tee "$out/cases.md"
