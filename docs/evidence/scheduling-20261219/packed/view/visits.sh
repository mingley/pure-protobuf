#!/usr/bin/env bash
# Continue in the output directory printed by replay.sh.
set -euo pipefail
run=${1:?absolute path from replay.sh}
core=${CORE:-3}
data=$(cd "$(dirname "$0")" && pwd)
cd "$run/src"
test "$(git rev-parse HEAD)" = c4073632b1ab3c4048c5d418a873fbd1c8577e0f
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-1}
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
git apply --check --reverse "$data/view.patch"
git apply "$data/visits.patch"
for arm in view before; do
  if [[ $arm == before ]]; then git apply -R "$data/view.patch"; fi
  flock -s 9
  cargo build --release --locked --manifest-path tests/proof/codec_benchmark/Cargo.toml \
    --target-dir "$run/target"
  cp "$run/target/release/pbrs-codec-proof" "$run/$arm-visits"
  flock -u 9
done
git apply -R "$data/visits.patch"
git diff --quiet HEAD --
git apply "$data/view.patch"
flock 9
taskset -c "$core" python3 -B "$data/visits.py" "$run" --capture
