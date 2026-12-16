#!/usr/bin/env bash
# Run from the repository root with protoc on PATH and a fresh absolute output directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass a new absolute scratch directory}
[[ $out = /* && ! -e $out ]]
mkdir -p "$out/src"
cp bench/sx/{Cargo.toml,Cargo.lock} "$out/"
python3 -B - "$out/Cargo.toml" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
s = p.read_text()
assert s.count('"../.."') == 2
p.write_text(s.replace('"../.."', json.dumps(str(Path.cwd()))))
PY
cat > "$out/owner.proto" <<'PROTO'
syntax = "proto2";
package owner;
message Leaf { optional int32 x = 1; optional int32 y = 2; }
message Pair { required int32 a = 1; required int32 b = 2; }
message Payload { optional bytes data = 1; }
message Frame {
  optional Leaf child = 1;
  repeated Leaf items = 2;
  optional Pair both = 3;
  optional Payload blob = 4;
  optional Frame next = 5;
}
PROTO
cat > "$out/build.rs" <<'RS'
use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for profile in ["normal", "owned", "boxed"] {
        let dir = out.join(profile);
        fs::create_dir_all(&dir).unwrap();
        let mut config = pbrs::codegen::Config::new();
        if profile == "boxed" {
            config.boxed(".");
        }
        config
            .out_dir(dir)
            .owned_message_fields(profile == "owned")
            .bytes([".owner.Payload.data"])
            .no_reflect(true)
            .emit_json(false)
            .emit_text(false)
            .compile_protos(&["owner.proto"], &["."])
            .unwrap();
    }
    prost_build::Config::new()
        .compile_protos(&["owner.proto"], &["."])
        .unwrap();
}
RS
cp "$here/probe.rs" "$out/src/main.rs"
cargo run --locked --offline --manifest-path "$out/Cargo.toml"
