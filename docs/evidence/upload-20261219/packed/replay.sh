#!/usr/bin/env bash
# Run from a pure-protobuf checkout on Linux with the pinned Rust and protoc.
# This applies the experimental decoder only to the second build.
set -euo pipefail
base=94a5e8b813bac9bb33f4ffdcc0e353599e367a85
patch="$(dirname "$0")/window.patch"
run=$(mktemp -d)
core=${CORE:-3}
printf 'Results in %s\n' "$run"
git worktree add --detach "$run/src" "$base"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
build_codec() {
  local manifest="$run/src/tests/proof/codec_benchmark/Cargo.toml" label="$1"
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$run/target" 2>&1 | tee "$run/$label.log"
  grep -F "Compiling pbrs " "$run/$label.log"
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-cpu"
  cargo build --locked --release --manifest-path "$manifest" --target-dir "$run/target" --features allocations
  cp "$run/target/release/pbrs-codec-proof" "$run/$label-counts"
}
build_codec before
git -C "$run/src" apply < "$patch"
[[ $(git hash-object "$run/src/src/wire.rs") == cf085a3d72c6875ff8fc899941efd289ec76d5e6 ]]
build_codec current
sha256sum "$run"/{before,current}-{cpu,counts}
cd "$run/src"
for suite in packed shuffled; do
  taskset -c "$core" python3 -B tests/proof/codec_benchmark/measure.py "--$suite" \
    --pairs 8 --samples 2 --seed 271027 --shipping "$run/current-cpu" --allocations "$run/current-counts" \
    --before "$run/before-cpu" "$run/before-counts" --output "$run/$suite"
  python3 -B bench/tables.py "$suite" "$run/$suite/samples.csv" --blocks 8 --cases
done
