#!/usr/bin/env bash
# Run in a new directory. The pbrs source and the shared consumer are pinned.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
base=099c102512e76ac24cf869542aa8f8f7c262f5e6
test "$(protoc --version)" = "libprotoc 35.1"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -- "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
cd -- "$1"
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p probe/src probe/examples probe/pbrs-0.2.4
git -C "$repo" archive "$base" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
    tar -x -C probe/pbrs-0.2.4
shared=docs/evidence/reflection-person-20261207
packed=docs/evidence/reflection-packed-20261213
git -C "$repo" show "$base:$shared/consumer.toml" > probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
git -C "$repo" show "$base:$shared/consumer.lock" > probe/Cargo.lock
git -C "$repo" show "$base:$shared/pool-reuse/meter.rs" > probe/src/meter.rs
git -C "$repo" show "$base:$packed/cases.proto" > cases.proto
git -C "$repo" show "$base:$packed/cases.py" | python3 -B -
python3 -B "$study/inputs.py"
cp "$study/probe.rs" probe/src/main.rs
git -C "$repo" show "$base:$shared/pool-reuse/pool_paths.rs" |
    sed -n '/^fn clock() -> u64 {/,/^}/p' | sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
sed -n '/^```rust$/,/^```$/p' "$study/README.md" | sed '/^```/d' > probe/examples/reuse.rs
build=(cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen)
"${build[@]}" --example reuse
target/release/examples/reuse
cp target/release/reflection-screen clocked
"${build[@]}" --features measure-alloc
cp target/release/reflection-screen metered
git -C "$repo" show "$base:docs/evidence/packed-conversion-20261212/flame.py" |
    sed 's/pbrs_codec_proof::main/reflection_screen::batch/g;s/fresh packed setter and first write, 16 words/packed decode, 256 IDs/;s/reused output, 4096 iterations and warm-up/256 iterations/;s/up to 12/up to 32/;s/360/780/;s/358 -/778 -/' > flame.py
BASE="$base" python3 -B "$study/capture.py"
python3 -B "$study/report.py" results
