#!/usr/bin/env bash
# Build a fresh bare-metal consumer without changing the host workspace.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/src"
cp "$here/alloc.rs" "$work/src/lib.rs"
cp "$root/Cargo.lock" "$work/"
cat > "$work/Cargo.toml" <<TOML
[workspace]
[package]
name = "packed-consumer"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
pbrs = { path = "$root", default-features = false, features = ["alloc-only"] }
TOML
cd "$work"
cargo build --offline --target thumbv7em-none-eabi
