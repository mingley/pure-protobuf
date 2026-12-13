#!/usr/bin/env bash
# Run the same test_messages_proto3 field 76 fixtures as short_peers.py.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/src"
cp "$root/Cargo.lock" "$work/"
cat > "$work/Cargo.toml" <<TOML
[package]
name = "short-packed-ids"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "$root" }
prost = "=0.14.4"
TOML
cat > "$work/src/main.rs" <<'RS'
use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};
use pbrs::rt::{PackedBool, PackedI64, PackedS64, PackedU32};
use prost::Message;

#[derive(Clone, PartialEq, Message)]
struct Ids {
    #[prost(int64, repeated, packed = "true", tag = "76")]
    ids: Vec<i64>,
}

fn check(payload: &[u8], following: &[u8], expected: Option<&[i64]>) {
    let mut bytes = vec![0xe2, 4, payload.len() as u8];
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(following);
    let native = TestAllTypesProto3::parse(&bytes);
    let shared = TestAllTypesProto3::parse_bytes(bytes.clone().into());
    let other = Ids::decode(bytes.as_slice());
    for result in [
        PackedI64::validate_bytes(payload),
        PackedBool::validate_bytes(payload),
        PackedS64::validate_bytes(payload),
        PackedU32::validate_bytes(payload),
    ] {
        assert_eq!(result.is_ok(), expected.is_some());
    }
    if let Some(values) = expected {
        let other = other.unwrap();
        assert_eq!(other.ids, values);
        assert_eq!(other.encode_to_vec(), bytes);
        for message in [native.unwrap(), shared.unwrap()] {
            assert!(message.packed_int64().iter().eq(values.iter().copied()));
            assert_eq!(message.serialize().unwrap(), bytes);
        }
    } else {
        assert!(native.is_err() && shared.is_err() && other.is_err());
    }
}

fn main() {
    for width in 1..=9 {
        let mut data = vec![0x80; width];
        check(&data, &[0xe2, 4, 1, 1], None);
        data[width - 1] = 2;
        check(&data, &[], Some(&[2 << (7 * (width - 1))]));
    }
    let mut data = [0x80; 10];
    data[8..].copy_from_slice(&[1, 2]);
    check(&data, &[], Some(&[1 << 56, 2]));
    data[8] = 0x80;
    check(&data, &[], None);
    println!("pbrs and Prost passed 10 valid reads, 9 truncations and 1 overflow rejection.");
}
RS
cargo run --offline --manifest-path "$work/Cargo.toml"
