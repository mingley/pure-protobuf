#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?absolute scratch directory}
export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
app="$CARGO_TARGET_DIR/large-probe"
mkdir -p "$app/src/bin"
cp "$here/values.rs" "$app/src/bin/values.rs"
cargo run --locked --release --manifest-path "$app/Cargo.toml" --features stock --bin values
