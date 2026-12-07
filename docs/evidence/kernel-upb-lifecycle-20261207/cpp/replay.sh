#!/usr/bin/env bash
# Rebuild only generated C++ code, the glue, and the shipping pbrs consumer.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(realpath "$1")
crate=$(realpath "$2")
mkdir -p -- "$3"
work=$(realpath "$3")
cpu=$4
cd "$work"
mkdir -p downloads sysroot gen rust/src
python3 - "$here/packages.json" <<'PY'
import hashlib, io, json, pathlib, subprocess, sys, urllib.request, zipfile
for name, checksum in json.loads(pathlib.Path(sys.argv[1]).read_text()).items():
    archive = pathlib.Path("downloads") / name
    if not archive.exists():
        archive.write_bytes(urllib.request.urlopen("https://conda.anaconda.org/conda-forge/linux-64/" + name).read())
    if hashlib.sha256(archive.read_bytes()).hexdigest() != checksum:
        raise ValueError("wrong package: " + name)
    with zipfile.ZipFile(archive) as z:
        payload, = (p for p in z.namelist() if p.startswith("pkg-"))
        data = subprocess.check_output(["zstd", "-qd", "-c"], input=z.read(payload))
        subprocess.run(["tar", "-xf", "-", "--no-same-owner", "-C", "sysroot"], input=data, check=True)
PY
export LD_LIBRARY_PATH="$work/gen:$work/sysroot/lib"
[[ $(sysroot/bin/protoc --version) == "libprotoc 35.1" ]]
pin=9b3b3377510308e7a9838d18788765a36aaaaf6b
git -C "$repo" show "$pin:proto/codec_cases.proto" > codec_cases.proto
git -C "$repo" show "$pin:tonic-bench/checked_v4/codec_cases.u.pb.rs" > rust/src/cases.rs
sysroot/bin/protoc -I . --cpp_out=gen codec_cases.proto
printf '%s\n' 'id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5' |
    sysroot/bin/protoc -I . --encode=cases.Scalars codec_cases.proto > rust/wire.bin
printf '%s  %s\n' d48cac237f805fc5a0e54e161683b225c39805491d75c22fdfc083f5073cf5ba "$crate" | sha256sum -c -
sha256sum -c <<'HASHES'
0cf288e21b4b02780f0cb7777586e29299c064dec1ec4cd9fb10636e100c6cd6  rust/wire.bin
e46337aa57e11739e462f56fcedcf8f0553fb7a8933356a239893a7f2c0d35af  rust/src/cases.rs
ad911f4401d3f91e23da0b2db98a134ebbdf3c0234b5c9683718d32485744150  gen/codec_cases.pb.h
255c2aaf51cb59e360bbaa8b4fe77aab1450553bb0f038fc5dae48c1733f2e1b  gen/codec_cases.pb.cc
HASHES
tar xf "$crate" -C rust
cp "$here/../consumer.lock" rust/Cargo.lock
cp "$here/main.rs" rust/src/main.rs
cp "$here/consumer.toml" rust/Cargo.toml
cp "$here/build.rs" rust/
flags=(-std=c++17 -O3 -DNDEBUG -fPIC -I"$work/sysroot/include" -I"$work/gen")
g++ "${flags[@]}" -c gen/codec_cases.pb.cc -o gen/schema.o
g++ "${flags[@]}" -c "$here/peer.cc" -o gen/peer.o
read -ra libs <<< "$(PKG_CONFIG_PATH="$work/sysroot/lib/pkgconfig" pkg-config --libs-only-l protobuf)"
g++ -shared -Wl,-z,defs gen/schema.o gen/peer.o -L"$work/sysroot/lib" -Wl,-rpath-link,"$work/sysroot/lib" "${libs[@]}" -o gen/libcpppeer.so
export CARGO_TARGET_DIR="$work/target"
cargo +1.100.0 build --release --locked --manifest-path rust/Cargo.toml
binary="$CARGO_TARGET_DIR/release/pbrs-kernel-lifecycle"
sha256sum "$binary" gen/libcpppeer.so sysroot/lib/libprotobuf.so.35.1.0 > candidate-binaries.sha256
ldd "$binary" > loaded-libraries.txt
grep -Fq "libprotobuf.so.35.1.0 => $work/sysroot/lib/" loaded-libraries.txt
if grep -Eq 'not found|libprotobuf.so.32|libupb\.so' loaded-libraries.txt; then
    echo 'unexpected native library resolution' >&2
    exit 1
fi
"$binary" verify
if [[ $cpu != verify ]]; then
    taskset -c "$cpu" python3 "$here/run.py" "$binary" > samples.csv
fi

# The post-candidate crate uses its committed package manifest and sources.
linked=c1c367ef1b8139f5cb96afdc02d40442ce70b7cc
mkdir -p linked-tree linked-rust/src
git -C "$repo" archive "$linked" -- Cargo.toml Cargo.lock build.rs rust-toolchain.toml src \
    README.md LICENSE-APACHE LICENSE-MIT proto vendor pbrs-grpc/Cargo.toml pbrs-grpc/src/lib.rs \
    protobuf-tonic/Cargo.toml protobuf-tonic/src/lib.rs examples/greeter examples/axum-cohost \
    examples/tonic-ports | tar -xf - -C linked-tree
sha256sum -c <<'HASHES'
fd87e02ba0124271d57917b7d3b1b1313a7f5417874e07f1293aac91e8df4441  rust/pbrs-0.2.4/src/runtime/arena.rs
04af0cd8b39d4528ccea7a63549395636f10246069768fdfc712ac78afb62ce5  linked-tree/src/runtime/arena.rs
HASHES
cp rust/{Cargo.lock,build.rs,wire.bin} linked-rust/
cp rust/src/{cases.rs,main.rs} linked-rust/src/
sed 's@path="pbrs-0.2.4"@path="../linked-tree"@' rust/Cargo.toml > linked-rust/Cargo.toml
cargo +1.100.0 build --release --locked --manifest-path linked-rust/Cargo.toml
sha256sum "$binary" gen/libcpppeer.so sysroot/lib/libprotobuf.so.35.1.0 > linked-binaries.sha256
"$binary" verify
if [[ $cpu != verify ]]; then
    taskset -c "$cpu" python3 "$here/run.py" "$binary" > samples-linked.csv
fi
