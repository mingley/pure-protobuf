#!/usr/bin/env bash
set -euo pipefail
out=$1
arm=$2
[[ "$arm" == base || "$arm" == trial ]]
export CARGO_TARGET_DIR="$out/target"
export CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_PROFILE_RELEASE_LTO=false
cargo build --offline --locked --release --no-default-features --manifest-path "$out/src/rpc-bench/Cargo.toml"
cp "$CARGO_TARGET_DIR/release/rpc-bench" "$out/$arm"
(cd "$out" && sha256sum "$arm" src/pbrs-grpc/src/server/drain.rs src/rpc-bench/Cargo.lock > "$arm.sha256")
