#!/usr/bin/env bash
# Reuse the locked, independently checked public consumer for both revisions.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
readers="$study/../reflection-packed-read"
repo=$(git -C "$study" rev-parse --show-toplevel)
export repo RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
start=41f60cef92694676a1109f8398358468af7a2dba
updated=421fa3b3b8279f04d677e4d92de867a7ea6c0c22
test "$(git -C "$repo" rev-parse "$updated^")" = "$start"
git -C "$repo" diff --exit-code "$start" "$updated" -- . ':!src/table.rs' ':!tests/dynamic.rs'
mkdir -- "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
cd -- "$1"
mkdir harness
cp "$readers"/{inputs.py,report.py,probe.rs,README.md} harness/
# Keep the same 17 cases and emit the flame graph for fixed32 instead of IDs.
sed 's/key == "ids"/key == "words"/' "$readers/capture.py" > harness/capture.py
sed -e '/^repo=/d' -e "s/^base=.*/base=$start/" -e 's/256 IDs/256 fixed32/' \
    "$readers/rerun.sh" > harness/rerun.sh
bash harness/rerun.sh run
cd run
export CARGO_TARGET_DIR="$PWD/target"
cp "$study/growth.rs" probe/examples/
mkdir segments

controls() {
    mv results "$1"
    cargo run --locked --release --manifest-path probe/Cargo.toml --features measure-alloc \
        --example growth > "$1/growth.csv"
    python3 -B "$study/results.py" --segments "$1"
}
controls before
mv clocked before/

git -C "$repo" archive "$updated" src/table.rs | tar -x -C probe/pbrs-0.2.4
touch probe/pbrs-0.2.4/src/table.rs
build=(cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen)
"${build[@]}"
cp target/release/reflection-screen clocked
"${build[@]}" --features measure-alloc
cp target/release/reflection-screen metered
BASE="$updated" python3 -B ../harness/capture.py
controls after
python3 -B "$study/results.py" --capture
