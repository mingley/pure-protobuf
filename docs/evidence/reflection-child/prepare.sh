#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
ref="$study/../reflection-person-20261207"
packed="$study/../reflection-packed-20261213"
short="$study/../reflection-short"
git -C "$repo" diff --quiet 205600c6c290c301918d93470ee024cb75c795ea -- docs/evidence/{reflection-packed-20261213,reflection-short,reflection-person-20261207}
test "$(protoc --version)" = "libprotoc 35.1"
mkdir -- "$1"
cd -- "$1"
mkdir -p probe/src probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
cp "$packed/cases.proto" .
python3 -B "$packed/cases.py"
python3 -B "$short/inputs.py"
python3 -B "$study/fixtures.py"
sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" |
    sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
sed 's/len(costs) == 117/len(costs) == 156/;s/several\/reuse/nested\/reuse/' "$short/profile.py" > profile.py
