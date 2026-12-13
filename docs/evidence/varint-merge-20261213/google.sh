#!/usr/bin/env bash
# Use the repo's existing SDK pin to build Google's own Rust/upb bindings.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
mkdir -- "${1:?new scratch directory}"
cd -- "$1"
test "$(protoc --version)" = "libprotoc 35.1"
mkdir src proto
cp "$repo/v4_tat/Cargo.toml" .
# Use the same SDK and build dependencies as the measured devloop.
cp "$repo/bench/devloop/Cargo.lock" .
cp "$repo/proto/codec_cases.proto" proto/
protoc -Iproto --rust_out=src --rust_opt=experimental-codegen=enabled,kernel=upb proto/codec_cases.proto
cat > src/main.rs <<'RS'
include!("generated.rs");
use protobuf::Parse as _;
use std::io::Read;

fn main() {
    let mut stream = Vec::new();
    std::io::stdin().read_to_end(&mut stream).unwrap();
    let mut rows = stream.as_slice();
    while let Some((&size, data)) = rows.split_first() {
        let (wire, next) = data.split_at(usize::from(size));
        rows = next;
        match Id::parse(wire) {
            Ok(msg) => println!("{}", msg.id()),
            Err(_) => println!("rejected"),
        }
    }
}
RS
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --bin v4_tat
python3 -B - "$here" "$CARGO_TARGET_DIR/debug/v4_tat" <<'PY'
import subprocess
import sys
sys.path.insert(0, sys.argv[1])
from peer import inputs

cases = [(kind, b"\x08\x2a" + wire, value) for kind, wire, value in inputs()]
data = b"".join(bytes([len(wire)]) + wire for _, wire, _ in cases)
rows = subprocess.check_output([sys.argv[2]], input=data).splitlines()
for raw, (kind, wire, expected) in zip(rows, cases, strict=True):
    p = subprocess.run(["protoc", "-Iproto", "--decode=cases.Id", "proto/codec_cases.proto"],
                       input=wire, capture_output=True)
    if p.returncode and b"Failed to parse input" not in p.stderr:
        raise RuntimeError(p.stderr)
    cpp = None if p.returncode else int(p.stdout.removeprefix(b"id: ").strip() or b"0")
    rust = None if raw == b"rejected" else int(raw)
    if kind == "overflow":
        expected = -1 if wire[-1] & 1 else (1 << 63) - 1
    if not cpp == rust == expected:
        raise ValueError((kind, wire.hex(), cpp, rust, expected))
print(len(rows), "cases matched across Google Rust/upb and protoc 35.1")
PY
