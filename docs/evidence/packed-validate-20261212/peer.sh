#!/usr/bin/env bash
# Test the guide and the boundary fixture in an independent Rust consumer.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/src"
cat > "$work/Cargo.toml" <<TOML
[package]
name = "pbrs-peer-ids"
version = "0.0.0"
edition = "2024"
publish = false
[workspace]
[dependencies]
pbrs = { path = "$root" }
prost = "=0.14.4"
TOML
cp Cargo.lock "$work/"
sed -n '/^### Read packed integers from a complete message/,/^### Forward a packed field/p' docs/benchmarks.md |sed -n '/^```rust$/,/^```$/{ /^```/d; p; }' > "$work/src/main.rs"
cat >> "$work/src/main.rs" <<'RS'
#[derive(Clone, PartialEq, prost::Message)]
struct Ids {
    #[prost(int64, repeated, packed = "true", tag = "76")]
    ids: Vec<i64>,
}
fn main() {
    use pbrs::{Parse, gencode::TestAllTypesProto3};
    use prost::Message;
    check_ids().unwrap();
    let mut input = vec![0xe2, 4, 120];
    input.resize(123, 0);
    let payload = &mut input[3..];
    payload[7..9].copy_from_slice(&[0x80, 1]);
    for start in [14, 24, 55, 110] {
        payload[start..start + 9].fill(0xff);
        payload[start + 9] = 1;
    }
    let ids = Ids::decode(input.as_slice()).unwrap();
    assert_eq!(ids.ids.len(), 83);
    assert_eq!(ids.encode_to_vec(), input);
    assert!(
        TestAllTypesProto3::parse(&input)
            .unwrap()
            .packed_int64()
            .iter()
            .eq(ids.ids)
    );
    for offset in [23, 33, 64, 119] {
        input[3 + offset] = 2;
        assert!(Ids::decode(input.as_slice()).is_err());
        assert!(TestAllTypesProto3::parse(&input).is_err());
        assert!(TestAllTypesProto3::parse_bytes(input.clone().into()).is_err());
        input[3 + offset] = 1;
    }
    println!(
        "check_ids passed, 83 values matched and all 4 overflow cases rejected by pbrs and Prost 0.14.4"
    );
}
RS
cargo run --offline --manifest-path "$work/Cargo.toml"
