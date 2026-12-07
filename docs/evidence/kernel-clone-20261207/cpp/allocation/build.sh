#!/usr/bin/env bash
# Run from any directory. Build files are written under OUT_DIR.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source=$(realpath "$1")
work=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
lib=$work/sysroot/lib
cp "$source" "$out/copy.cc"
patch -s -d "$out" -p1 < "$here/counts.patch"
read -ra libs <<< "$(PKG_CONFIG_PATH="$lib/pkgconfig" pkg-config --libs-only-l protobuf)"
g++ -std=c++17 -O3 -DNDEBUG -fPIC -Wall -Wextra -rdynamic \
    -I"$work/gen" -isystem "$work/sysroot/include" "$out/copy.cc" "$here/meter.cc" "$work/gen/schema.o" \
    -L"$lib" "-Wl,-rpath-link,$lib" "-Wl,--disable-new-dtags,-rpath,$lib" "${libs[@]}" \
    -o "$out/copy-cpp" -ldl
"$out/copy-cpp" --meter-verify
"$out/copy-cpp" --verify
