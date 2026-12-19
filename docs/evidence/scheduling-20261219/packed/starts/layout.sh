#!/usr/bin/env bash
# Additional x86-64 control for the ascending int64 regression, after tail.sh.
set -euo pipefail
files=$(cd "$(dirname "$0")" && pwd)
run=$(cd "$1" && pwd)
dest="$run/layout"
mkdir "$dest"
cd "$run/src"
test "$(git rev-parse HEAD)" = 9561e10120e3a81f6d4b37bf705421830df9aaa3
test -z "$(git status --porcelain)"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
git apply "$files/controls.patch"
for arm in before trial; do
    if [[ $arm == trial ]]; then
        git apply "$files/trial.patch"
        git apply "$files/tail.patch"
    fi
    touch src/packed.rs src/wire.rs tests/proof/codec_benchmark/src/main.rs
    cargo rustc --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
        --target-dir "$run/target" --bin pbrs-codec-proof -- \
        -C llvm-args=-align-all-functions=6 2>&1 | tee "$dest/$arm.log"
    grep -F 'Compiling pbrs ' "$dest/$arm.log"
    grep -F 'Compiling pbrs-codec-proof ' "$dest/$arm.log"
    cp "$run/target/release/pbrs-codec-proof" "$dest/control-$arm"
done
git apply -R "$files/tail.patch"
git apply -R "$files/trial.patch"
git apply -R "$files/controls.patch"
git diff --quiet HEAD --
(cd "$dest"; sha256sum control-{before,trial} >controls.sha256)
python3 -B "$files/layout.py" "$run" | tee "$dest/offsets.csv"
flock -u 9
flock 9
taskset -c "${CORE:-3}" python3 -B "$files/controls.py" "$dest" --measure
