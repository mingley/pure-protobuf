#!/usr/bin/env bash
# No arguments replays the archived results without compiling or running a workload.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    python3 -B "$study/study.py"
    exec python3 -B "$study/study.py" repeat
fi
if [[ $# != 1 ]]; then echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
ref="$study/../reflection-person-20261207"
base=a94fb1bf44c022a900a7c6b9916bd5b4be425898
trial=411e2936eabade84ce85106332051341cee42f2c
test "$(protoc --version)" = "libprotoc 35.1"
git -C "$repo" diff --quiet "$base" -- docs/evidence/reflection-person-20261207/{consumer.toml,consumer.lock,pool-reuse/{meter.rs,pool_paths.rs}} docs/evidence/packed-conversion-20261212/flame.py vendor/google/rust/test/extensions.proto
mkdir -- "$1"
cd -- "$1"
mkdir -p probe/src probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
cp "$study/cases.proto" .
python3 -B "$study/cases.py"
cp "$study/probe.rs" probe/src/main.rs
sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" | sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
sed 's/pbrs_codec_proof::main/reflection_screen::batch/g;s/fresh packed setter and first write, 16 words/packed int32, 256 IDs/;s/reused output, 4096 iterations and warm-up/reused output, 256 iterations/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for label in base trial; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin | tar -x -C probe/pbrs-0.2.4
    touch probe/pbrs-0.2.4/src/dynamic.rs
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen
    cp target/release/reflection-screen "$label.cpu"
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen --features measure-alloc
    cp target/release/reflection-screen "$label.alloc"
    python3 -B "$study/costs.py" "$label" native "$label"
done
python3 -B "$study/costs.py" base peer peer
python3 -B "$study/study.py" capture
python3 -B "$study/study.py" capture repeat
