#!/usr/bin/env bash
# Build generated C++ and direct upb consumers with the same protobuf prefix.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PROTOBUF_PREFIX:?Set PROTOBUF_PREFIX to the protobuf 35.1 install root}
out=${1:?Pass a new output directory}
export PATH="$prefix/bin:$PATH"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
[[ "$(protoc --version)" == "libprotoc 35.1" ]]
[[ "$(pkg-config --modversion protobuf)" == "35.1.0" ]]
[[ -x "$prefix/bin/protoc-gen-upb" && -x "$prefix/bin/protoc-gen-upb_minitable" ]]
mkdir "$out"
cd "$out"
protoc -I "$here" --cpp_out=. --upb_out=. --upb_minitable_out=. tags.proto
cc -std=c11 -I. -I"$prefix/include" "$here/upb.c" tags.upb_minitable.c \
   "$prefix/lib/libupb.a" -L"$prefix/lib" -lutf8_range -o upb
read -ra libs <<< "$(pkg-config --libs-only-l protobuf)"
c++ -std=c++17 -I. -I"$prefix/include" -L"$prefix/lib" -Wl,-rpath-link,"$prefix/lib" \
   "$here/cpp.cc" tags.pb.cc "${libs[@]}" -o cpp
