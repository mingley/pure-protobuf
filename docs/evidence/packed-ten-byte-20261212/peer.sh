#!/usr/bin/env bash
# Compare both Rust parsers against a matching Prost field in a fresh consumer.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/src"
cat > "$work/Cargo.toml" <<TOML
[package]
name = "pbrs-peer-uint64"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "$root" }
prost = "=0.14.4"
TOML
cp Cargo.lock "$work/"
sed -n '/^fn compare_signed_deltas()/,/^}$/p' docs/benchmarks.md > "$work/src/main.rs"
cat >> "$work/src/main.rs" <<'RS'
use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3};
use prost::Message;

#[derive(Clone, PartialEq, Message)]
struct Ids {
    #[prost(uint64, repeated, packed = "true", tag = "78")]
    ids: Vec<u64>,
}

fn main() {
    compare_signed_deltas().unwrap();
    let mut bytes = vec![0xf2, 4, 26];
    for tenth in [0, 1] {
        bytes.extend_from_slice(&[0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0xc9, tenth]);
    }
    bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    let ids = Ids::decode(bytes.as_slice()).unwrap();
    let low = 0x4910_1c30_5080_c101_u64;
    assert_eq!(ids.ids, [low, low | (1 << 63), 1, 2, 3, 4, 5, 6]);
    let shorter = ids.encode_to_vec();
    assert_eq!(shorter.len(), bytes.len() - 1);
    for parsed in [
        TestAllTypesProto3::parse(&bytes).unwrap(),
        TestAllTypesProto3::parse_bytes(bytes.clone().into()).unwrap(),
    ] {
        assert!(parsed.packed_uint64().iter().eq(ids.ids.iter().copied()));
        assert_eq!(parsed.serialize().unwrap(), shorter);
    }

    let check_error = |input: Vec<u8>| {
        assert!(Ids::decode(input.as_slice()).is_err());
        assert!(TestAllTypesProto3::parse(&input).is_err());
        assert!(TestAllTypesProto3::parse_bytes(input.into()).is_err());
    };
    for offset in [12, 22] {
        for invalid in [2, 0x80] {
            let mut changed = bytes.clone();
            changed[offset] = invalid;
            check_error(changed);
        }
        let mut cut = bytes[..offset].to_vec();
        cut[2] = (offset - 3) as u8;
        check_error(cut);
    }
    println!("Size example passed. pbrs and Prost 0.14.4 matched all eight values, the encoding and six errors");
}
RS
cargo run --offline --manifest-path "$work/Cargo.toml"
