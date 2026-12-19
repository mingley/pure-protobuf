#!/usr/bin/env bash
# Reuse the direct-view driver. "view" labels the candidate in the visits CSV.
set -euo pipefail
files=$(cd "$(dirname "$0")" && pwd)
base=ecf6fdfa24abab2c805ef4d3a816c98c2093a40a
core=${CORE:-3}
run=$(mktemp -d)
printf 'Results in %s\n' "$run"
git worktree add --detach "$run/src" "$base"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-1}
cd "$run/src"
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
args=(--release --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml --target-dir "$run/target")
for arm in before view; do
  if [[ $arm == view ]]; then git apply "$files/cache.patch"; fi
  touch src/packed.rs src/codegen/messages.rs
  for kind in cpu counts visits; do
    flags=()
    if [[ $kind == visits ]]; then git apply "$files/../view/visits.patch"; fi
    if [[ $kind == counts ]]; then flags+=(--features allocations); fi
    cargo build "${args[@]}" "${flags[@]}" 2>&1 | tee "$run/$arm-$kind.log"
    grep -F 'Compiling pbrs-codec-proof ' "$run/$arm-$kind.log"
    if [[ $kind == cpu ]]; then grep -F 'Compiling pbrs ' "$run/$arm-$kind.log"; fi
    cp "$run/target/release/pbrs-codec-proof" "$run/$arm-$kind"
    if [[ $kind == visits ]]; then git apply -R "$files/../view/visits.patch"; fi
  done
done
git apply -R "$files/cache.patch"
git diff --quiet HEAD --
(cd "$run"; sha256sum {before,view}-{cpu,counts,visits} >binaries.sha256)
flock -u 9
flock 9
taskset -c "$core" python3 -B "$files/../view/counts.py" "$run/before-counts" "$run/view-counts" --out "$run"
taskset -c "$core" python3 -B "$files/../view/visits.py" "$run" --capture
for suite in packed shuffled; do
  taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 8 --samples 2 --seed 271027 --shipping "$run/view-cpu" --allocations "$run/view-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 -B bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 8 --cases
done
