#!/usr/bin/env bash
# First argument is a fresh replay directory containing generator and both plugins.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
schema="$study/../packed-fallback-20261212"
build=${PBRS_PROTOBUF_BUILD:-"$(git -C "$study" rev-parse --show-toplevel)/target/conformance-build"}
test "$("$build/protoc" --version)" = 'libprotoc 35.1'
cd "${1:?pass the replay directory}"
mkdir -p renamed/src
cp "$study/renamed.rs" renamed/src/lib.rs
echo 'fn main() { renamed::check_setters() }' > renamed/src/main.rs
cat > renamed/Cargo.toml <<'TOML'
[package]
name = "renamed"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
wire = { package = "pbrs", path = "../generator", default-features = false, features = ["alloc-only"] }
TOML
export CARGO_TARGET_DIR="$PWD/renamed/target"
for side in base trial; do
    "$build/protoc" -I "$schema" --plugin="protoc-gen-pbrs=$PWD/$side-plugin" \
        --pbrs_out=renamed/src --pbrs_opt=runtime_crate=wire,alloc_only=true "$schema/list.proto"
    cargo run --offline --features wire/std --manifest-path renamed/Cargo.toml
    cargo check --offline --manifest-path renamed/Cargo.toml --lib --target thumbv7em-none-eabi
    echo "$side generated code passed on the trial runtime"
done
