#!/usr/bin/env bash
# Use the original generated services and lock. Keep every probe in a fresh export.
set -euo pipefail
base=72886fb554a25b10cbd0092bded240b86308da77
root=$(git rev-parse --show-toplevel)
proof="$root/docs/evidence/rx-10c"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

git -C "$root" archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml \
  clippy.toml build.rs src proto vendor protobuf-tonic rpc-bench pbrs-grpc examples README.md |
  tar -x -C "$work"
(
  cd "$work"
  git apply --check "$proof/sites.patch"
  git apply "$proof/sites.patch"
  mkdir -p pbrs-grpc/src/copy_counts rpc-bench/src/native_prost/wakes
  cp "$proof/waits.rs" pbrs-grpc/src/copy_counts/
  cp "$proof/traces.rs" rpc-bench/src/native_prost/wakes/
  export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
  cargo test --locked --manifest-path rpc-bench/Cargo.toml --features copy-counts \
    --bin rpc-bench native_prost::wakes::four_replies -- --exact --nocapture
) | python3 -B "$proof/report.py" --stdin
