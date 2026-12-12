#!/usr/bin/env bash
# Run the same consumer with bindings from each generator and the new runtime.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
test "$(protoc --version)" = "libprotoc 35.1"
mkdir -- "${1:?pass a new directory}"
cd -- "$1"
export CARGO_INCREMENTAL=0
mkdir -p consumer/src before after
cat > batch.proto <<'PROTO'
syntax = "proto3";
package demo;
message Batch {
  repeated fixed32 readings = 81;
  repeated sfixed32 signed32 = 82;
  repeated float floats = 83;
  repeated fixed64 counters = 84;
  repeated sfixed64 signed64 = 85;
  repeated double doubles = 86;
}
PROTO
for version in before after; do
    rev=7117f5c86dfa0fc98adcaa1cc1e4658fc950648c
    if [[ $version == after ]]; then rev=3c7915ac95ac30b167ae092c8f13aa2c950aa207; fi
    git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
        tests/frontend_corpus pbrs-grpc protobuf-tonic examples grpc_remap | tar -x -C "$version"
    # Both revisions use the same package version. Isolate Cargo fingerprints.
    export CARGO_TARGET_DIR="$PWD/$version/target"
    cargo build --locked --manifest-path "$version/Cargo.toml" -p pbrs --bin protoc-gen-pbrs
    protoc --plugin="protoc-gen-pbrs=$CARGO_TARGET_DIR/debug/protoc-gen-pbrs" \
        --pbrs_out="$version" --pbrs_opt=stubs=none batch.proto
    cp "$version/batch.rs" "consumer/src/$version.rs"
done
cd consumer
test "$(grep -c 'append_wire' src/before.rs)" = 6
test "$(grep -c 'append_fixed_run' src/after.rs)" = 6
cat > Cargo.toml <<'TOML'
[package]
name = "split-fixed-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[dependencies]
pbrs = { path = "../after" }
TOML
cat > src/main.rs <<'RS'
use pbrs::{Parse, Serialize};
mod after;
mod before;

fn main() {
    for number in 81u16..=86 {
        let width = if number < 84 { 4 } else { 8 };
        let key = number << 3 | 2;
        let tag = [key as u8 | 0x80, (key >> 7) as u8];
        let mut split = Vec::new();
        let mut combined = tag.to_vec();
        combined.push(7 * width);
        let mut start = 0;
        for count in [1, 0, 4, 2] {
            split.extend(tag);
            split.push(count * width);
            let end = start + count * width;
            split.extend(start..end);
            combined.extend(start..end);
            start = end;
        }
        let frozen = before::Batch::parse(&split).unwrap();
        let fresh = after::Batch::parse(&split).unwrap();
        assert_eq!(frozen.serialized_len(), combined.len());
        assert_eq!(fresh.serialized_len(), combined.len());
        assert_eq!(frozen.serialize().unwrap(), combined);
        assert_eq!(fresh.serialize().unwrap(), combined);
        split.extend(tag);
        split.extend([1, 0]);
        assert!(before::Batch::parse(&split).is_err());
        assert!(after::Batch::parse(&split).is_err());
    }
    println!("Both generators passed all six types with unequal, empty and malformed runs");
}
RS
cp ../after/Cargo.lock Cargo.lock
cargo run --offline --quiet
