#!/usr/bin/env bash
# Build the literal example against a one-field schema and verify with a newer schema.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
echo 'syntax = "proto3"; message Id { int64 id = 1; }' > packet.proto
echo 'syntax = "proto3"; message Id { int64 id = 1; int64 tracking = 2; }' > newer.proto
cat > groups.proto <<'PROTO'
syntax = "proto2";
message Id {
  optional int64 id = 1;
  optional int64 tracking = 2;
  optional group Event = 16 {
    optional group Detail = 2048 { optional int64 value = 1; }
  }
}
PROTO
cat > Cargo.toml <<TOML
[package]
name = "rewrite-id"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "$repo" }
[build-dependencies]
pbrs = { path = "$repo" }
TOML
cp "$repo/Cargo.lock" .
cat > build.rs <<'RS'
fn main() {
    pbrs::codegen::compile_protos(&["packet.proto"], &["."]).unwrap();
}
RS
mkdir src
{
    echo 'mod packet { include!(concat!(env!("OUT_DIR"), "/packet.rs")); }'
    echo 'use packet::Id;'
    sed -n '/^```rust$/,/^```$/{ /^```/d; p; }' "$here/README.md"
    cat <<'RS'
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut buf = Vec::with_capacity(32);
    let capacity = buf.capacity();
    for id in [16384, -1, 7] {
        let input = std::fs::read(format!("{id}.in"))?;
        rewrite_id(&input, id, &mut buf)?;
        assert_eq!(buf.capacity(), capacity);
        let mut message = Id::parse(&input)?;
        assert_eq!(message.serialized_len(), input.len());
        message.set_id(id);
        let mut exact = vec![0; message.serialized_len()];
        let mut free = exact.as_mut_slice();
        message.encode(&mut free)?;
        assert!(free.is_empty());
        assert_eq!(exact, buf);
        assert_eq!(message.serialize()?, buf);
        std::fs::write(format!("{id}.out"), &buf)?;
    }
    assert!(rewrite_id(&[0x10, 0x80], 1, &mut buf).is_err());
    Ok(())
}
RS
} > src/main.rs
echo 'id: 1 tracking: 300' | protoc -I. --encode=Id newer.proto > 16384.in
extra='tracking: 300 Event { Detail { value: 99 } }'
echo "id: 3 $extra" | protoc -I. --encode=Id groups.proto > ./-1.in
echo "id: -1 $extra" | protoc -I. --encode=Id groups.proto > expected.bin
echo 'id: 2' | protoc -I. --encode=Id newer.proto > 7.in
cargo run --quiet
printf 'id: 16384\ntracking: 300\n' | diff -u - <(protoc -I. --decode=Id newer.proto < 16384.out)
printf 'id: 7\n' | diff -u - <(protoc -I. --decode=Id newer.proto < 7.out)
cmp expected.bin ./-1.out
protoc -I. --decode=Id groups.proto < ./-1.out
echo 'All three messages matched. The last has no tracking number or groups.'
