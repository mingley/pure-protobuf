#!/usr/bin/env bash
# Compare both decoded Timestamp fields using the same wire bytes as tests/runtime.rs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
mkdir -- "${1:?new scratch directory}"
cd -- "$1"
mkdir src
cp "$repo/tests/proof/codec_benchmark/Cargo.lock" .
cat > Cargo.toml <<EOF
[workspace]
[package]
name = "boundary-check"
version = "0.0.0"
edition = "2024"
[dependencies]
pbrs = { path = "$repo" }
prost = "=0.14.4"
prost-types = "=0.14.4"
EOF
cat > src/main.rs <<'RS'
use pbrs::ClearAndParse;
use prost::Message;
use std::io::{self, Read};

fn main() {
    let mut stream = Vec::new();
    io::stdin().read_to_end(&mut stream).unwrap();
    let mut input = stream.as_slice();
    let mut native = pbrs::wkt::Timestamp::new();
    let mut prost = prost_types::Timestamp::default();
    while let Some((&n, rest)) = input.split_first() {
        let (wire, next) = rest.split_at(n.into());
        input = next;
        native.set_nanos(0);
        prost.nanos = 0;
        native.merge_from_bytes(wire).unwrap();
        prost.merge(wire).unwrap();
        assert_eq!(
            (native.seconds(), native.nanos()),
            (prost.seconds, prost.nanos)
        );
        println!("{} {}", prost.seconds, prost.nanos);
    }
}
RS
python3 -B - <<'PY'
from google.protobuf import __version__
from google.protobuf.internal.api_implementation import Type
from google.protobuf.timestamp_pb2 import Timestamp
import subprocess

if (__version__, Type()) != ("7.35.1", "upb"):
    raise SystemExit("select Python protobuf 7.35.1 with the upb backend")
stream = bytearray()
expected = []
for width in range(3, 11):
    for mask in range(1 << (width - 1)):
        wire = bytearray([8, 0x85])
        wire.extend(0x80 | ((mask >> i) & 1) for i in range(width - 1))
        wire[-1] &= 0x7f
        wire.extend([16, 7])
        stream.append(len(wire))
        stream.extend(wire)
        msg = Timestamp.FromString(bytes(wire))
        expected.append(f"{msg.seconds} {msg.nanos}".encode())
actual = subprocess.check_output(["cargo", "run", "--offline"], input=stream).splitlines()
if len(expected) != 1020 or expected != actual:
    raise ValueError("Timestamp boundary mismatch")
print(len(actual), "Timestamp cases matched pbrs, Prost 0.14.4 and Python upb", __version__)
PY
