#!/usr/bin/env bash
# From a repo checkout with the pinned Rust and protoc.
set -euo pipefail
files=$(cd "$(dirname "$0")" && pwd)
base=c4073632b1ab3c4048c5d418a873fbd1c8577e0f
core=${CORE:-3}
run=$(mktemp -d)
printf 'Results in %s\n' "$run"
git worktree add --detach "$run/src" "$base"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-1}
cd "$run/src"
build_codec() {
  local label=$1
  local args=(--release --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml --target-dir "$run/target")
  touch src/packed.rs src/codegen/messages.rs
  cargo build "${args[@]}" 2>&1 | tee "$run/$label.log"
  grep -F 'Compiling pbrs ' "$run/$label.log"
  grep -F 'Compiling pbrs-codec-proof ' "$run/$label.log"
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-cpu"
  cargo build "${args[@]}" --features allocations 2>&1 | tee "$run/$label-counts.log"
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-counts"
  sha256sum "$run/$label-cpu" "$run/$label-counts"
}
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
build_codec before
flock -u 9
git apply "$files/view.patch"
flock -s 9
build_codec view
flock -u 9
flock 9
taskset -c "$core" python3 -B "$files/counts.py" "$run/before-counts" "$run/view-counts" --out "$run"
for suite in packed shuffled; do
  taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 8 --samples 2 --seed 271027 --shipping "$run/view-cpu" --allocations "$run/view-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 -B bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 8 --cases
done
