#!/usr/bin/env bash
set -euo pipefail
files=$(cd "$(dirname "$0")" && pwd)
run=${1:-$(mktemp -d)}
base=9561e10120e3a81f6d4b37bf705421830df9aaa3
echo "Results in $run"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
if [[ ! -d $run/src ]]; then git worktree add --detach "$run/src" "$base"; fi
cd "$run/src"
test "$(git rev-parse HEAD)" = "$base"
test -z "$(git status --porcelain)"
git apply "$files/controls.patch"
for arm in before trial; do
    if [[ $arm == trial ]]; then git apply "$files/trial.patch"; fi
    touch src/packed.rs src/wire.rs tests/proof/codec_benchmark/src/main.rs
    cargo build --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
        --target-dir "$run/target" 2>&1 | tee "$run/control-$arm.log"
    grep -F 'Compiling pbrs ' "$run/control-$arm.log"
    grep -F 'Compiling pbrs-codec-proof ' "$run/control-$arm.log"
    cp "$run/target/release/pbrs-codec-proof" "$run/control-$arm"
done
git apply -R "$files/trial.patch"
git apply -R "$files/controls.patch"
git diff --quiet HEAD --
(cd "$run"; sha256sum control-{before,trial} >controls.sha256)
flock -u 9
flock 9
taskset -c "${CORE:-3}" python3 -B "$files/controls.py" "$run" --measure
