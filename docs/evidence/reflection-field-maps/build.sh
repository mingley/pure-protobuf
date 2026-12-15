#!/usr/bin/env bash
# Build the same locked application as the short-read comparison.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pin=2d78c9d5b2e4912a5c9826532becc2359502a00c
mkdir -- "${1:?pass a fresh work directory}"
bash "$here/../reflection-short-read/build.sh" "$1" "$pin"
cd "$1"

repo=$(git -C "$here" rev-parse --show-toplevel)
git -C "$repo" show "$pin:pbrs-grpc/proto/channelz.fds" > channelz.fds
git -C "$repo" show "$pin:pbrs-grpc/proto/grpc_testing_test.fds" > grpc.fds
git -C "$repo" show "$pin:vendor/google/conformance_fds.bin" > google.fds
# First nine whole FileDescriptorProto records through test_messages_proto2.proto.
head -c 31431 google.fds > legacy.fds
echo 'e9c9c4051981e478bd6983ad52f4cdc1272fc4d7f4750717ac29b33d625d8763  legacy.fds' | sha256sum -c -
python3 -B "$here/controls.py"

export RUSTUP_TOOLCHAIN=1.100.0 CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -p probe/examples
cp "$here/"{index,load}.rs probe/examples/
# Share the mixed consumer's process CPU clock.
sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs |
    sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/examples/index.rs
cargo build --locked --release --manifest-path probe/Cargo.toml --example index
cp target/release/examples/index clocked
cargo build --locked --release --manifest-path probe/Cargo.toml --features measure-alloc --example index --example load
cp target/release/examples/index metered
cp target/release/examples/load load
python3 -B "$here/capture.py"
