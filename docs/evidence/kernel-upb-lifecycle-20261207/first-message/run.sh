#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 4 ]]; then
    echo "usage: bash run.sh REPO LIBLIBUPB_A EMPTY_WORK_DIR CPU_OR_verify_OR_prepare" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
parent=$(dirname "$here")
root=$(realpath "$1")
archive=$(realpath "$2")
mkdir -p "$3"
work=$(realpath "$3")
mode=$4
rev=da798cc79bc2b5cd65d4e115a0c0d789d81bbd16
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
headers=${UPB_HEADERS:-$(python3 - <<'PY'
import os
from pathlib import Path
home = Path(os.environ.get("CARGO_HOME", Path.home()/".cargo"))
print(next((home/"registry/src").glob("*/protobuf-4.35.1-release/libupb/upb/upb.h")).parents[1])
PY
)}
headers=$(realpath "$headers")
sha_check() {
    [[ $(sha256sum "$1" | cut -d' ' -f1) == "$2" ]] || { echo "checksum mismatch: $1" >&2; exit 1; }
}
sha_check "$headers/upb/upb.h" a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec
mkdir "$work/checkout" "$work/probe" "$work/results"
git -C "$root" archive "$rev" Cargo.toml Cargo.lock README.md src build.rs clippy.toml rustfmt.toml \
    vendor/google/conformance_fds.bin protobuf-tonic pbrs-grpc examples | tar -x -C "$work/checkout"
cd "$work/probe"
mkdir lib src
cp "$archive" lib/liblibupb.a
cp "$parent/consumer.lock" Cargo.lock
cp "$parent/peer.c" peer.c
git apply --include=peer.c --unidiff-zero "$parent/stages/stage-probe.patch"
git -C "$root" show "$rev:tonic-bench/checked_v4/codec_cases.u.pb.rs" > src/cases.rs
git -C "$root" show "$rev:proto/codec_cases.proto" > codec_cases.proto
printf '%s\n' 'id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5' |
    protoc -I . --encode=cases.Scalars codec_cases.proto > wire.bin
python3 "$here/fixtures.py" codec_cases.proto
python3 - <<'PY'
import re
from pathlib import Path
m = re.search(r'cases__Scalars_msg_init\.0\s*=\s*::protobuf::__internal::runtime::build_mini_table\("([^"]+)"\)', Path("src/cases.rs").read_text())
assert m and m[1] == "$+P)P/P.P+P P"
Path("mini.txt").write_text(m[1])
PY
sha_check src/cases.rs e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af
sha_check wire.bin 0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6
sha_check node2.bin a8e551776719f30404520e7319de03c56fe3be74b06397a2ffeeba753b6739e3
sha_check node4.bin 9ead82001668348802d9016de7c5ad61320cacd92b4ab55f2f483c0e77ded063
sha_check node8.bin fb135ea6c87e51651628a6a93f9ed693a4c1dd32740d30773b29ef3986871336
sha_check ../checkout/src/runtime/arena.rs fd87e02ba0124271d57917b7d3b1b1313a7f5417874e07f1293aac91e8df4441
for component in peer node meter; do
    case "$component" in
        peer) src=peer.c; lib=probe ;;
        node) src="$here/node.c"; lib=node ;;
        meter) src="$parent/stages/meter.c"; lib=meter ;;
    esac
    cc -O3 -DNDEBUG -std=c99 -isystem "$headers" -isystem "$headers/third_party/utf8_range" -c "$src" -o "lib/$component.o"
    ar crs "lib/lib$lib.a" "lib/$component.o"
done
cp "$here/probe.rs" src/main.rs
cp "$here/meter.rs" src/meter.rs
cat >Cargo.toml <<'TOML'
[package]
name="pbrs-kernel-lifecycle"
version="0.0.0"
edition="2021"
publish=false
[workspace]
[dependencies]
protobuf={package="pbrs",path="../checkout"}
[features]
meter=[]
TOML
cat >build.rs <<'RS'
fn main() {
    println!("cargo:rustc-link-search=native={}/lib", env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rustc-link-lib=static=probe");
    println!("cargo:rustc-link-lib=static=libupb");
    println!("cargo:rerun-if-changed=lib/libprobe.a");
    println!("cargo:rerun-if-changed=lib/liblibupb.a");
}
RS
if [[ $mode == prepare ]]; then exit 0; fi
cp ../checkout/src/runtime/arena.rs "$work/original-arena.rs"
for label in base inline linked; do
    if [[ $label != base ]]; then
        cp "$work/original-arena.rs" ../checkout/src/runtime/arena.rs
        git -C "$work/checkout" apply --unidiff-zero "$here/$label.patch"
        if [[ $label == inline ]]; then
            digest=161b1f134d797539eae8ff3813119a0ba5ca043eb6213b5d382d9dfc2de21123
        else
            digest=04af0cd8b39d4528ccea7a63549395636f10246069768fdfc712ac78afb62ce5
        fi
        sha_check ../checkout/src/runtime/arena.rs "$digest"
    fi
    cargo +1.100.0 build --release --locked --bin pbrs-kernel-lifecycle
    cp "$CARGO_TARGET_DIR/release/pbrs-kernel-lifecycle" "$work/$label-time"
    "$work/$label-time" verify
    cargo +1.100.0 build --release --locked --bin pbrs-kernel-lifecycle --features meter
    "$CARGO_TARGET_DIR/release/pbrs-kernel-lifecycle" > "$work/results/$label.alloc.csv"
done
for label in inline linked; do
    if [[ $mode == verify ]]; then
        python3 "$here/summarize.py" "$here/$label-samples-a.csv" "$work/results/base.alloc.csv" "$work/results/$label.alloc.csv"
        continue
    fi
    for series in a b; do
        flags=()
        if [[ $series == b ]]; then flags+=(--reverse); fi
        rows="$work/results/$label-samples-$series.csv"
        python3 "$here/drive.py" "$work/base-time" "$work/$label-time" "$mode" "$rows" "${flags[@]}"
        python3 "$here/summarize.py" "$rows" "$work/results/base.alloc.csv" "$work/results/$label.alloc.csv"
    done
done
if [[ $mode != verify ]]; then
    python3 "$here/bracket.py" "$work/base-time" "$work/linked-time" "$mode" "$work/results/bracket.csv"
    python3 "$here/bracket_summary.py" "$work/results/bracket.csv"
fi
