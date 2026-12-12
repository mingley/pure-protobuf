#!/usr/bin/env bash
# Exercise the forwarding example with old Rust bindings and a newer Google schema.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

echo 'syntax = "proto3"; message Id { int64 id = 1; }' > packet.proto
cat > forward.proto <<'PROTO'
syntax = "proto2";
message ForwardId {
  optional int64 id = 1;
  repeated int64 sequence = 2;
  repeated group Detail = 3 { optional int64 count = 4; }
  optional fixed32 bits = 5;
  optional bytes payload = 6;
  optional fixed64 stamp = 7;
}
PROTO
cat > incoming.txt <<'TEXT'
id: 1
sequence: 300
sequence: 1
Detail {
  count: 7
}
bits: 42
payload: "hello"
stamp: 99
TEXT
sed 's/^id: 1$/id: 16384/' incoming.txt > expected.txt
protoc -I. --encode=ForwardId forward.proto < incoming.txt > incoming.bin
protoc -I. --encode=ForwardId forward.proto < expected.txt > expected.bin

# Compile the literal guide snippet with the crate's public build.rs entry point.
cat > Cargo.toml <<TOML
[package]
name = "forward-id"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "$repo" }
[build-dependencies]
pbrs = { path = "$repo" }
TOML
cat >build.rs <<'RS'
fn main() {
    pbrs::codegen::compile_protos(&["packet.proto"], &["."]).unwrap();
}
RS
mkdir src
{
    echo 'mod packet { include!(concat!(env!("OUT_DIR"), "/packet.rs")); }'
    echo 'use packet::Id;'
    echo 'fn main() {'
    sed -n '/^```rust$/,/^```$/{ /^```/d; p; }' "$here/README.md"
    echo 'assert!(Id::parse(&[0x1b, 0x20, 7]).is_err());'
    echo 'assert!(Id::parse(&[0x1b, 0x20, 7, 0x24]).is_err());'
    echo '}'
} > src/main.rs
cargo run --quiet
cmp expected.bin outgoing.bin
protoc -I. --decode=ForwardId forward.proto < outgoing.bin | diff -u expected.txt -
echo 'Forwarded ID and unknown fields match protoc.'
