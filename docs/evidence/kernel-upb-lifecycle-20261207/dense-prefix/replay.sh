#!/usr/bin/env bash
# Build two optimized public consumers with and without the checked cursor.
set -euo pipefail
if [[ $# -ne 5 ]]; then
    echo "usage: bash replay.sh REPO NEW_WORK UPB_HEADERS LIBLIBUPB_A GOOGLE_CPP_SYSROOT" >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(realpath "$1")
mkdir -- "$2"
work=$(realpath "$2")
headers=$(realpath "$3")
upb=$(realpath "$4")
cpp=$(realpath "$5")
source_rev=ef55ff1be55fdbbb393ad89d677a1741c4ecb466
evidence=docs/evidence/kernel-upb-lifecycle-20261207
cd "$work"
mkdir -p core probe/src out cpp wire
git -C "$repo" archive "$source_rev" src Cargo.toml Cargo.lock README.md build.rs vendor/google/conformance_fds.bin | tar xf - -C core
[[ $(protoc --version) == 'libprotoc 35.1' ]]
[[ $(LD_LIBRARY_PATH="$cpp/lib" "$cpp/bin/protoc" --version) == 'libprotoc 35.1' ]]
git -C "$repo" show "$source_rev:$evidence/required-validation/controls.proto" >controls.proto
git -C "$repo" show "$source_rev:$evidence/resolved-fields/wide.proto" >wide.proto
# Run these separately so each generated module has the measured source.
for schema in controls.proto wide.proto; do
    protoc -I. --rust_out=probe/src --rust_opt=experimental-codegen=enabled,kernel=upb "$schema"
done
git -C "$repo" show "$source_rev:tonic-bench/checked_v4/codec_cases.u.pb.rs" >probe/src/cases.rs
git -C "$repo" show "$source_rev:proto/codec_cases.proto" >codec_cases.proto
printf '%s\n' 'id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5' | protoc -I. --encode=cases.Scalars codec_cases.proto >probe/wire.bin
git -C "$repo" show "$source_rev:$evidence/unknown-first/probe.lock" >probe/Cargo.lock
git -C "$repo" show "$source_rev:$evidence/unknown-first/peer.c" >scalar-peer.c
cp "$here/probe.rs" probe/src/main.rs
cat > probe/Cargo.toml <<'TOML'
[package]
name="unknown-storage"
version="0.0.0"
edition="2021"
[workspace]
[features]
meter=[]
[dependencies]
protobuf={package="pbrs",path="../core",default-features=false}
TOML
python3 - "$here/builds.json" "$upb" "$cpp/lib/libprotobuf.so.35.1.0" "$headers/upb/upb.h" <<'PY'
import hashlib,json,re,sys
from pathlib import Path
files=json.loads(Path(sys.argv[1]).read_text())["file_sha256"]
for p in ["probe/src/cases.rs","probe/src/controls.u.pb.rs","probe/src/wide.u.pb.rs","probe/wire.bin","probe/Cargo.lock"]:
    assert hashlib.sha256(Path(p).read_bytes()).hexdigest()==files[p],p
for p in map(Path,sys.argv[2:4]):
    expected,=[h for name,h in files.items() if Path(name).name==p.name]
    assert hashlib.sha256(p.read_bytes()).hexdigest()==expected,p
assert hashlib.sha256(Path(sys.argv[4]).read_bytes()).hexdigest()=="a9fd697a9e280a180019bbf9d2ad735731896093a5a6edef00f88a3a9ce036ec"
desc=re.findall(r'build_mini_table\("([^"]+)"\)',Path("probe/src/wide.u.pb.rs").read_text())
assert len(desc)==2
Path("wide.mini").write_text(desc[0])
assert hashlib.sha256(Path("wide.mini").read_bytes()).hexdigest()==files["guarded/wide.mini"]
PY
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$work/target"}
export CARGO_INCREMENTAL=0
for arm in stock candidate; do
    if [[ $arm == candidate ]]; then
        gzip -dc "$here/candidate.patch.gz" | patch -d core -p1
    fi
    for link in ordinary seed73; do
        flags=()
        if [[ $link == seed73 ]]; then flags=(-- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73'); fi
        cargo +1.100.0 rustc --manifest-path probe/Cargo.toml --bin unknown-storage --release --offline --locked -j1 "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/unknown-storage" "out/$arm-$link"
        "out/$arm-$link" verify
    done
    cargo +1.100.0 build --manifest-path probe/Cargo.toml --bin unknown-storage --features meter --release --offline --locked -j1
    cp "$CARGO_TARGET_DIR/release/unknown-storage" "out/$arm-meter"
    "out/$arm-meter" verify
done
cc_flags=(-std=c99 -O3 -DNDEBUG -isystem "$headers" -isystem "$headers/third_party/utf8_range")
cc "${cc_flags[@]}" "$here/wide-peer.c" "$upb" -lm -o out/google-wide
cc "${cc_flags[@]}" scalar-peer.c "$upb" -lm -o out/google-scalar
LD_LIBRARY_PATH="$cpp/lib" "$cpp/bin/protoc" -I. --cpp_out=cpp wide.proto
read -ra cpp_libs <<< "$(PKG_CONFIG_PATH="$cpp/lib/pkgconfig" pkg-config --libs-only-l protobuf)"
g++ -std=c++17 -O3 -DNDEBUG -I"$cpp/include" -Icpp cpp/wide.pb.cc "$here/wide-peer.cc" -L"$cpp/lib" -Wl,-rpath-link,"$cpp/lib" "${cpp_libs[@]}" -o out/cpp-wide
LD_LIBRARY_PATH="$cpp/lib" ldd out/cpp-wide >cpp-libraries.txt
grep -F "libprotobuf.so.35.1.0 => $cpp/lib/" cpp-libraries.txt
for shape in wide_id wide_late wide_reverse wide_repeat wide_unknown oneof; do
    "out/stock-ordinary" wire "$shape" >"wire/$shape.bin"
    out/google-wide wide.mini "wire/$shape.bin" "$shape" 1
    LD_LIBRARY_PATH="$cpp/lib" out/cpp-wide "wire/$shape.bin" "$shape" 1
done
out/google-scalar verify known 1 probe/wire.bin
