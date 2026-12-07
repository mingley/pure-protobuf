#!/usr/bin/env bash
set -euo pipefail
if [[ $# -ne 5 ]]; then
    echo "usage: bash replay.sh REPO PBRS_CRATE LIBLIBUPB_A WORK_DIR CPU_OR_verify" >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(realpath "$1")
crate=$(realpath "$2")
archive=$(realpath "$3")
mkdir -p -- "$4"
work=$(realpath "$4")
mode=$5
headers=${UPB_HEADERS:-$(python3 - <<'PY'
import os
from pathlib import Path
base = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
print(next((base / "registry/src").glob("*/protobuf-4.35.1-release/libupb/upb/upb.h")).parents[1])
PY
)}
headers=$(realpath "$headers")
required_hash() {
    [[ $(sha256sum "$1" | cut -d' ' -f1) == "$2" ]] || { echo "unexpected checksum: $1" >&2; exit 1; }
}
required_hash "$crate" d48cac237f805fc5a0e54e161683b225c39805491d75c22fdfc083f5073cf5ba
required_hash "$headers/upb/upb.h" a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec
cd "$work"
mkdir -p src lib
tar -xf "$crate"
git -C "$repo" show 9b3b3377510308e7a9838d18788765a36aaaaf6b:tonic-bench/checked_v4/codec_cases.u.pb.rs > src/cases.rs
git -C "$repo" show 9b3b3377510308e7a9838d18788765a36aaaaf6b:proto/codec_cases.proto > codec_cases.proto
printf '%s\n' 'id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5' |
    protoc -I . --encode=cases.Scalars codec_cases.proto > wire.bin
required_hash src/cases.rs e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af
required_hash wire.bin 0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6
python3 - <<'PY'
import re
from pathlib import Path
text = Path("src/cases.rs").read_text()
desc = re.search(r'cases__Scalars_msg_init\.0\s*=\s*::protobuf::__internal::runtime::build_mini_table\("([^"]+)"\)', text)
assert desc and desc[1] == "$+P)P/P.P+P P"
Path("mini.txt").write_text(desc[1])
PY
cp "$here/probe.rs" src/main.rs
cp "$here/consumer.lock" Cargo.lock
cp "$archive" lib/liblibupb.a
cc -O3 -DNDEBUG -std=c99 -isystem "$headers" -isystem "$headers/third_party/utf8_range" -c "$here/peer.c" -o lib/peer.o
ar crs lib/libprobe.a lib/peer.o
cat > Cargo.toml <<'TOML'
[package]
name="pbrs-kernel-lifecycle"
version="0.0.0"
edition="2021"
publish=false
[workspace]
[dependencies]
protobuf={package="pbrs",path="pbrs-0.2.4"}
TOML
cat > build.rs <<'RS'
fn main() {
    println!("cargo:rustc-link-search=native={}/lib", env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rustc-link-lib=static=probe");
    println!("cargo:rustc-link-lib=static=libupb");
    println!("cargo:rerun-if-changed=lib/libprobe.a");
    println!("cargo:rerun-if-changed=lib/liblibupb.a");
}
RS
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
cargo +1.100.0 build --release --locked
bin="$CARGO_TARGET_DIR/release/pbrs-kernel-lifecycle"
sha256sum "$bin" "$archive" "$crate"
"$bin" verify
if [[ "$mode" != verify ]]; then
    taskset -c "$mode" "$bin" > "$work/samples.csv"
    python3 "$here/summary.py" "$work/samples.csv"
fi
