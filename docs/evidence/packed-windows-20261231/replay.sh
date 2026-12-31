#!/usr/bin/env bash
# Run from a pure-protobuf checkout on Linux with the pinned Rust and protoc.
set -euo pipefail
before=cd51c093496e60a803c1a5ac35756a1ab6758c82
current=c566e8b298d877c6e373107deee3eee844a6e1e4
run=$(mktemp -d)
core=${CORE:-3}
printf 'Results in %s\n' "$run"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
build_codec() {
  local label="$1" revision="$2"
  git worktree add --detach "$run/$label" "$revision"
  local args=(--locked --release --manifest-path "$run/$label/tests/proof/codec_benchmark/Cargo.toml" --target-dir "$run/target-$label")
  cargo build "${args[@]}"
  cp "$run/target-$label/release/pbrs-codec-proof" "$run/$label-cpu"
  cargo build "${args[@]}" --features allocations
  cp "$run/target-$label/release/pbrs-codec-proof" "$run/$label-counts"
}
build_codec before "$before"
build_codec current "$current"
sha256sum "$run"/{before,current}-{cpu,counts}
cd "$run/current"
for suite in packed shuffled; do
  taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 8 --samples 2 --seed 271027 --shipping "$run/current-cpu" --allocations "$run/current-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 -B bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 8 --cases
done
