#!/usr/bin/env bash
# Recheck the original 17 inputs, 80 setup cases and 32 pool cases.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../reflection-empty-read"
reader="$here/../reflection-packed-read"
repo=$(git -C "$here" rev-parse --show-toplevel)
base=df6f5030587ece3ff2419f9662f86be8742e7eeb
export CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0 RUSTUP_TOOLCHAIN=1.100.0
export repo
mkdir "${1:?pass a new output directory}"
cd "$1"
mkdir harness
cp "$reader"/{inputs.py,report.py,probe.rs,README.md,capture.py} harness/
sed -e '/^repo=/d' -e "s/^base=.*/base=$base/" "$reader/rerun.sh" >harness/rerun.sh
bash harness/rerun.sh run
cd run
export CARGO_TARGET_DIR="$PWD/target"
cp "$prior"/{setup.rs,pool.rs} probe/examples/
sed -n '/^fn clock() -> u64 {/,/^}/p' "$reader/../reflection-person-20261207/pool-reuse/pool_paths.rs" |
    sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/examples/setup.rs
for side in before after; do
    if [[ $side = after ]]; then
        bash "$here/tree.sh" probe/pbrs-0.2.4/src/dynamic.rs
        cargo build --locked --release --manifest-path probe/Cargo.toml
        cp target/release/reflection-screen clocked
        cargo build --locked --release --manifest-path probe/Cargo.toml --features measure-alloc
        cp target/release/reflection-screen metered
        BASE="$base-tree" python3 -B ../harness/capture.py
    fi
    mv results "$side"
    setup=(cargo build --locked --release --manifest-path probe/Cargo.toml --example setup)
    "${setup[@]}"
    cp target/release/examples/setup "$side/setup"
    "${setup[@]}" --features measure-alloc
    target/release/examples/setup > "$side/memory.csv"
    cargo run --locked --release --manifest-path probe/Cargo.toml --features measure-alloc \
        --example pool > "$side/pool.csv"
    if [[ $side = before ]]; then mv clocked before/; fi
done
PYTHONPATH="$prior" python3 -B -c 'import results as r; r.capture(); r.record_setup()'
