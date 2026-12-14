#!/usr/bin/env bash
# Check the selected runtime and its generator from a clean archive.
set -euo pipefail
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git -C "$repo" archive "${1:-HEAD}" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C "$work"
cd "$work"
cat >> proto/codec_cases.proto <<'PROTO'
message Widths {
  repeated string one = 1;
  repeated bytes two = 16;
  repeated string three = 2048;
  repeated bytes four = 262144;
  repeated string five = 33554432;
}
PROTO
cd tests/proof/codec_benchmark
sed -i '/^    .*Config::new()/a\        .bytes([".cases.Widths.four"])' build.rs
test "$(grep -c 'Widths.four' build.rs)" = 2
cat > tests/widths.rs <<'RS'
use pbrs::{Parse, Serialize};
use pbrs::rt::{Bytes, encode_len_field};
use prost::Message;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod p {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}
#[allow(dead_code, clippy::all)]
mod r {
    include!(concat!(env!("OUT_DIR"), "/prost/cases.rs"));
}

#[test]
fn tag_and_length_boundaries() {
    let mut wire = Vec::new();
    for number in [1, 16, 2048, 262144, 33554432] {
        for len in [0, 1, 127, 128, 16_383, 16_384] {
            encode_len_field(&mut wire, number, &vec![b'x'; len]);
        }
        let partial = &wire[..wire.len() - 1];
        assert!(r::Widths::decode(partial).is_err());
        assert!(p::Widths::parse(partial).is_err());
        assert!(p::Widths::parse_bytes(Bytes::copy_from_slice(partial)).is_err());
        let expected = r::Widths::decode(&wire[..]).unwrap();
        assert_eq!(expected.encode_to_vec(), wire);
        for value in [
            p::Widths::parse(&wire).unwrap(),
            p::Widths::parse_bytes(Bytes::copy_from_slice(&wire)).unwrap(),
        ] {
            let output = value.serialize().unwrap();
            assert_eq!(output, wire);
            assert_eq!(r::Widths::decode(&output[..]).unwrap(), expected);
        }
    }
}
RS
CARGO_TARGET_DIR="$work/target" cargo test --locked --test widths
