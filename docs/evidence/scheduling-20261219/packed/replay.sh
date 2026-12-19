#!/usr/bin/env bash
# Run from a pure-protobuf checkout with the pinned Rust and protoc.
set -euo pipefail
mode=${1:-matrix}
case "$mode" in
  matrix|growth) trials=(lane) ;;
  screens) trials=(fresh mixed lane) ;;
  *) echo 'Usage: bash replay.sh [matrix|growth|screens]' >&2; exit 2 ;;
esac
files=$(cd "$(dirname "$0")" && pwd)
base=81f6bf09dc4cdba57555f91159168395e1c0cc71
core=${CORE:-3}
run=$(mktemp -d)
printf 'Results in %s\n' "$run"
git worktree add --detach "$run/src" "$base"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
codec="$run/src/tests/proof/codec_benchmark"
if [[ $mode == growth ]]; then
  cp "$files/growth.rs" "$codec/src/main.rs"
fi
build_codec() {
  local label=$1
  local args=(--release --locked --manifest-path "$codec/Cargo.toml" --target-dir "$run/target")
  touch "$run/src/src/packed.rs"
  cargo build "${args[@]}" 2>&1 | tee "$run/$label.log"
  grep -F 'Compiling pbrs ' "$run/$label.log"
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-cpu"
  if [[ $mode == growth ]]; then
    "$run/$label-cpu" | tee "$run/$label-growth.txt"
    return
  fi
  cargo build "${args[@]}" --features allocations
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-counts"
  sha256sum "$run/$label-cpu" "$run/$label-counts"
}
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
build_codec before
for trial in "${trials[@]}"; do
  git -C "$run/src" apply < "$files/$trial.patch"
  for file in packed wire; do
    hash=$(git hash-object "$run/src/src/$file.rs")
    grep -Fq "..$hash 100644" "$files/$trial.patch"
  done
  build_codec "$trial"
  git -C "$run/src" apply -R < "$files/$trial.patch"
done
flock -u 9
if [[ $mode == growth ]]; then exit 0; fi
cd "$run/src"
flock 9
if [[ $mode == screens ]]; then
  taskset -c "$core" python3 -B "$files/screens.py" "$run"
  exit 0
fi
for suite in packed shuffled; do
  taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 8 --samples 2 --seed 271027 --shipping "$run/lane-cpu" --allocations "$run/lane-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 -B bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 8 --cases
done
