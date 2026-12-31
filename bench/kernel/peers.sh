#!/usr/bin/env bash
# Add the strongest C upb builds to a directory that bench/kernel.sh made.
#
# CLANG names a clang for x86-64 or AArch64, version 22 or newer. Older
# compilers lack the calls that the fast parser of upb 36 needs, so they build
# only 35.1. CLANG=ziglang downloads the clang 22.1.8 in the ziglang wheel
# (100 MB) and changes nothing outside the directory.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${1:?directory from bench/kernel.sh}
cc=${CLANG:?path of a clang, or ziglang}

# Name, release and commit.
peers=(
    'upb-35-clang v35.1 35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03'
    'upb-36-clang v36.2 2c74169b34066ceb8ddb6b882fcb3fb32d737a55'
    'upb-main-clang main e64331e8f0843d425d189f9724232fcacba0d1fc'
)

if [[ $cc == ziglang ]]; then
    [[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Set CLANG to a clang 22' >&2; exit 1; }
    mkdir "$out/ziglang"
    echo 'ziglang==0.17.1 --hash=sha256:ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54' > "$out/ziglang.txt"
    python3 -m pip install --quiet --no-deps --only-binary :all: --require-hashes \
        --target "$out/ziglang" -r "$out/ziglang.txt"
    cc=$out/clang
    # Zig targets an old libc unless told otherwise.
    printf '#!/bin/sh\nexec "%s" cc -target x86_64-linux-gnu.2.35 "$@"\n' "$out/ziglang/ziglang/zig" > "$cc"
    chmod +x "$cc"
fi
"$cc" --version | head -1 | tee -a "$out/versions.txt"

modern=1
"$cc" -E -x c - <<< '
#if !__has_attribute(preserve_none) || !__has_attribute(musttail)
#error
#endif' &> /dev/null || modern=0

for peer in "${peers[@]}"; do
    read -r name release commit <<< "$peer"
    if [[ $release != v35.1 && $modern == 0 ]]; then
        echo "Skipped $name, which needs clang 22" >&2
        continue
    fi
    source="$out/source-$name"
    git init --quiet "$source"
    git -C "$source" sparse-checkout set --no-cone /upb/ /third_party/utf8_range/ /src/file_lists.cmake
    git -C "$source" fetch --quiet --depth 1 --filter=blob:none \
        https://github.com/protocolbuffers/protobuf.git "$commit"
    git -C "$source" checkout --quiet FETCH_HEAD
    echo "$name $release $(git -C "$source" rev-parse HEAD)" | tee -a "$out/versions.txt"
    cmake -S bench/kernel -B "$out/build-$name" -Dname="$name" -DCMAKE_C_COMPILER="$cc" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS=-flto \
        -Dprotobuf_SOURCE_DIR="$source" -DCMAKE_RUNTIME_OUTPUT_DIRECTORY="$out" > /dev/null
    cmake --build "$out/build-$name" --parallel "${CARGO_BUILD_JOBS:-2}" > /dev/null
done
