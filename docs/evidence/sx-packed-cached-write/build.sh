#!/usr/bin/env bash
set -euo pipefail
out=${1:?give a scratch directory}
role=${2:?name this build}
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
cargo build --manifest-path "$out/app/Cargo.toml" --offline --locked --release
mkdir -p "$out/$role"
cp "$out/target/release/cache-width" "$out/$role/probe"
(cd "$out" && sha256sum src/src/packed.rs app/src/main.rs app/Cargo.lock "$role/probe" > "$role.sha256")
