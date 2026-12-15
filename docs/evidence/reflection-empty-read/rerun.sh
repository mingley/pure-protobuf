#!/usr/bin/env bash
# Reuse the locked, independently checked public consumer for both revisions.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
readers="$study/../reflection-packed-read"
repo=$(git -C "$study" rev-parse --show-toplevel)
export repo RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
start=d883b0d8339cff3bb2d5c581d863957d19899ed3
updated=6c7f2a9fc82bc80e05c32ace2b95fc4e543098d7
test "$(git -C "$repo" rev-parse "$updated^")" = "$start"
git -C "$repo" diff --exit-code "$start" "$updated" -- . ':!src/dynamic.rs' ':!tests/dynamic.rs' ':!tests/dynamic_required_merge.rs'
mkdir -- "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
cd -- "$1"
mkdir harness
cp "$readers"/{inputs.py,report.py,probe.rs,README.md} harness/
# Keep the same 17 cases and emit the flame graph for an empty message.
sed 's/key == "ids"/key == "empty"/' "$readers/capture.py" > harness/capture.py
sed -e '/^repo=/d' -e "s/^base=.*/base=$start/" -e 's/256 IDs/empty DynamicMessage decode/' \
    "$readers/rerun.sh" > harness/rerun.sh
bash harness/rerun.sh run
cd run
export CARGO_TARGET_DIR="$PWD/target"
cp "$study"/{setup.rs,pool.rs} probe/examples/
sed -n '/^fn clock() -> u64 {/,/^}/p' "$readers/../reflection-person-20261207/pool-reuse/pool_paths.rs" |
    sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/examples/setup.rs

controls() {
    mv results "$1"
    local setup=(cargo build --locked --release --manifest-path probe/Cargo.toml --example setup)
    "${setup[@]}"
    cp target/release/examples/setup "$1/setup"
    "${setup[@]}" --features measure-alloc
    target/release/examples/setup > "$1/memory.csv"
    cargo run --locked --release --manifest-path probe/Cargo.toml --features measure-alloc \
        --example pool > "$1/pool.csv"
}
controls before
mv clocked before/

git -C "$repo" archive "$updated" src/dynamic.rs | tar -x -C probe/pbrs-0.2.4
touch probe/pbrs-0.2.4/src/dynamic.rs
build=(cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen)
"${build[@]}"
cp target/release/reflection-screen clocked
"${build[@]}" --features measure-alloc
cp target/release/reflection-screen metered
BASE="$updated" python3 -B ../harness/capture.py
controls after
python3 -B "$study/results.py" --capture
