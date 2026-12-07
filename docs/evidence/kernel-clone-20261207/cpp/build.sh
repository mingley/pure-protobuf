#!/usr/bin/env bash
# Build from the pinned C++ sysroot and the archived schema into a fresh work directory.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
schema=$(realpath "$1")
root=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
cd "$out"
mkdir gen
ln -s "$root" sysroot
cp "$schema" codec_cases.proto
lib=$root/lib
export LD_LIBRARY_PATH="$lib"
[[ $(sysroot/bin/protoc --version) == "libprotoc 35.1" ]]
sysroot/bin/protoc -I . --cpp_out=gen codec_cases.proto
sha256sum -c <<'HASHES'
9e208951e54267cce75193bc763b0c0cf5bdac7b79e21808a0ea9cbe13348256  codec_cases.proto
ad911f4401d3f91e23da0b2db98a134ebbdf3c0234b5c9683718d32485744150  gen/codec_cases.pb.h
255c2aaf51cb59e360bbaa8b4fe77aab1450553bb0f038fc5dae48c1733f2e1b  gen/codec_cases.pb.cc
b1447a7be876b66bdaa16dc9273dd5f0b3466d458f9148f7b90a1746c74c5c09  sysroot/lib/libprotobuf.so.35.1.0
HASHES
flags=(-std=c++17 -O3 -DNDEBUG -fPIC)
g++ "${flags[@]}" -I"$root/include" -I"$out/gen" -c gen/codec_cases.pb.cc -o gen/schema.o
read -ra libs <<< "$(PKG_CONFIG_PATH="$lib/pkgconfig" pkg-config --libs-only-l protobuf)"
g++ "${flags[@]}" -Wall -Wextra -I"$out/gen" -isystem "$root/include" \
    "$here/copy.cc" gen/schema.o -L"$lib" "-Wl,-rpath-link,$lib" \
    "-Wl,--disable-new-dtags,-rpath,$lib" "${libs[@]}" -o copy-cpp
ldd ./copy-cpp > loaded-libraries.txt
grep -Fq "libprotobuf.so.35.1.0 => $lib/" loaded-libraries.txt
./copy-cpp --verify
