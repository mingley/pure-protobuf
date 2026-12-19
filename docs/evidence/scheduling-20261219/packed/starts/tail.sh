#!/usr/bin/env bash
# Reuse exactly the two baseline builds from replay.sh and controls.sh.
set -euo pipefail
files=$(cd "$(dirname "$0")" && pwd)
run=$(cd "$1" && pwd)
dest="$run/tail"
mkdir "$dest"
cd "$run/src"
test "$(git rev-parse HEAD)" = 9561e10120e3a81f6d4b37bf705421830df9aaa3
test -z "$(git status --porcelain)"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
(cd "$run" && sha256sum -c binaries.sha256 && sha256sum -c controls.sha256)
for file in before-{cpu,counts,visits} control-before; do cp "$run/$file" "$dest/"; done
build() {
    local label=$1
    shift
    touch tests/proof/codec_benchmark/src/main.rs
    cargo build --locked --release --manifest-path tests/proof/codec_benchmark/Cargo.toml \
        --target-dir "$run/target" "$@" 2>&1 | tee "$dest/$label.log"
    grep -F 'Compiling pbrs-codec-proof ' "$dest/$label.log"
    cp "$run/target/release/pbrs-codec-proof" "$dest/$label"
}
git apply "$files/trial.patch"
git apply "$files/tail.patch"
touch src/packed.rs src/wire.rs
git apply "$files/controls.patch"
build control-trial
grep -F 'Compiling pbrs ' "$dest/control-trial.log"
git apply -R "$files/controls.patch"
build view-cpu
build view-counts --features allocations
git apply "$files/../view/visits.patch"
build view-visits
git apply -R "$files/../view/visits.patch"
git apply -R "$files/tail.patch"
git apply -R "$files/trial.patch"
git diff --quiet HEAD --
(cd "$dest"; sha256sum {before,view}-{cpu,counts,visits} >binaries.sha256; sha256sum control-{before,trial} >controls.sha256)
flock -u 9
flock 9
core=${CORE:-3}
taskset -c "$core" python3 -B "$files/controls.py" "$dest" --measure
taskset -c "$core" python3 -B "$files/../view/counts.py" --same-allocations "$dest/before-counts" "$dest/view-counts" --out "$dest"
taskset -c "$core" python3 -B "$files/../view/visits.py" "$dest" --capture
for suite in packed shuffled; do
    taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
        --pairs 8 --samples 2 --seed 271027 --shipping "$dest/view-cpu" --allocations "$dest/view-counts" \
        --before "$dest/before-cpu" "$dest/before-counts" --output "$dest/$suite"
    python3 -B bench/tables.py "$suite" "$dest/$suite/samples.csv" --blocks 8 --cases
done
