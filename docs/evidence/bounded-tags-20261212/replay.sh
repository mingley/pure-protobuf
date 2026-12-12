#!/usr/bin/env bash
# Capture paired results for the same pbrs driver on both revisions.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=3bbdfb29630cb3620d52de0f5253abfc91235cca
bounded=28f0cbf26eb2aa2f2f6952996039384e3ea6a5da
mkdir -- "${1:?pass a fresh output directory}"
cd "$1"
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark |tar -x -C src
consumer=src/tests/proof/codec_benchmark
{
  echo 'use std::hint::black_box;'
  sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn cpu_ns()/p' "$consumer/src/main.rs" | sed '$d'
  sed -n '/^fn cpu_ns()/,/^}/p' "$consumer/src/main.rs"
  sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" |sed '$d'
  cat "$here/operations.rs"
} > driver.rs
cp driver.rs "$consumer/src/main.rs"
echo '659e2293edeab89a483f66ce25f38e6a7440ac792587ac97172e9cb9ae6d854b  driver.rs' | sha256sum --check -
git -C "$repo" show "$bounded:src/wire.rs" > bounded.rs
if [[ ${2:-} == --sources-only ]]; then
    exit 0
fi
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for variant in base bounded; do
    if [[ $variant == bounded ]]; then cp bounded.rs src/src/wire.rs; fi
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --locked --release --manifest-path "$consumer/Cargo.toml" "${args[@]}"
        cp target/release/pbrs-codec-proof "$variant.$mode"
        "./$variant.$mode" pbrs unpacked 16 1000
    done
done
python3 -B "$here/measure_tags.py" first.csv --capture bounded
python3 -B "$here/measure_tags.py" repeat.csv --long --capture bounded
