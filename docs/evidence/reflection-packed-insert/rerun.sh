#!/usr/bin/env bash
# Rebuild the earlier consumer first, then change only the runtime under test.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
readers="$study/../reflection-packed-read"
repo=$(git -C "$study" rev-parse --show-toplevel)
updated=d0e800041cc4143de609e890b8817e4795a705b7
bash "$readers/rerun.sh" "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
cd -- "$1"
mv results before
mv clocked before/
git -C "$repo" archive "$updated" src/dynamic.rs src/table.rs | tar -x -C probe/pbrs-0.2.4
touch probe/pbrs-0.2.4/src/{dynamic,table}.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 RUSTUP_TOOLCHAIN=1.100.0
build=(cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen)
"${build[@]}"
cp target/release/reflection-screen clocked
"${build[@]}" --features measure-alloc
cp target/release/reflection-screen metered
BASE="$updated" python3 -B "$readers/capture.py"
mv results after
python3 -B "$readers/report.py" after
python3 -B "$study/compare.py" --capture
