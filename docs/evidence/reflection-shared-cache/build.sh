#!/usr/bin/env bash
# Build the unchanged primary consumer, then a separate ownership control.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
study="$here/../reflection-short-read"
bash "$study/build.sh" "$1" "$2"
cd "$1"
export CARGO_TARGET_DIR="$PWD/target" RUSTUP_TOOLCHAIN=1.100.0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -p probe/examples
{
    sed '/^fn main()/,$d; /^use prost/d' probe/src/main.rs
    cat "$here/sharing.rs"
    sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs
} > probe/examples/sharing.rs
cat "$here/scaling.rs" > probe/examples/scaling.rs
sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs >> probe/examples/scaling.rs
cargo build --release --locked --manifest-path probe/Cargo.toml --example sharing --example scaling
cp target/release/examples/sharing "$2-sharing"
cp target/release/examples/scaling "$2-scaling"

# Measure the peer without constructing either version of the pbrs pool.
# Keep the same dependencies, timing, allocator and cost symbols.
if [[ ${3:-} = peer ]]; then
    mkdir -p peer-probe/src
    cp probe/{Cargo.toml,Cargo.lock} peer-probe/
    ln -s ../probe/pbrs-0.2.4 peer-probe/pbrs-0.2.4
    cp probe/src/meter.rs peer-probe/src/
    {
        sed '/^fn main()/,$d; /^use pbrs/d; s/, sync::Arc//' probe/src/main.rs
        cat "$here/peer.rs"
        sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs |
            sed '1i#[cfg(not(feature = "measure-alloc"))]'
    } > peer-probe/src/main.rs
    cargo build --release --locked --manifest-path peer-probe/Cargo.toml
    cp target/release/reflection-screen peer-clocked
    cargo build --release --locked --manifest-path peer-probe/Cargo.toml --features measure-alloc
    cp target/release/reflection-screen peer-metered
fi
