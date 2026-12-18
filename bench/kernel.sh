#!/usr/bin/env bash
# Compare the Google-generated Rust API and C upb. Pass a git revision to
# include an earlier Rust kernel with the same drivers and generated code.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?new absolute output directory}
[[ $out == /* && ! -e $out ]] || { echo 'Choose a new absolute path' >&2; exit 1; }
: "${UPB_INCLUDE:?protobuf 4.35.1-release libupb directory}"
[[ $(protoc --version) == 'libprotoc 35.1' ]] || { echo 'Use protoc 35.1' >&2; exit 1; }

mkdir -p "$out"
protoc -Ibench/kernel --rust_out="$out" --rust_opt=experimental-codegen=enabled,kernel=upb batch.proto
export BATCH_RS="$out/generated.rs" CARGO_TARGET_DIR="$out/target"
{
    git rev-parse HEAD
    rustc -Vv
    gcc --version | head -1
    protoc --version
    sha256sum "$UPB_INCLUDE/upb/upb.c" "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c"
} > "$out/versions.txt"

flags=(-O3 -DNDEBUG -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range")
gcc -std=c99 "${flags[@]}" -DUPB_BUILD_API=1 -c "$UPB_INCLUDE/upb/upb.c" -o "$out/upb.o"
gcc -std=c99 "${flags[@]}" -c "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c" -o "$out/utf8.o"
for suffix in '' -alloc; do
    gcc -std=c11 "${flags[@]}" ${suffix:+-DCOUNT} bench/kernel/peer.c "$out"/{upb,utf8}.o -lm -o "$out/upb$suffix"
done

build() {
    local role=$1
    local root=$2
    for suffix in '' -alloc; do
        cargo build --locked --release --manifest-path "$root/bench/kernel/Cargo.toml" ${suffix:+--features count}
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$role$suffix"
    done
}
build current .
if [[ -n ${2:-} ]]; then
    git rev-parse --verify "$2^{commit}" >> "$out/versions.txt"
    mkdir -p "$out/baseline/bench"
    git archive "$2" Cargo.toml Cargo.lock README.md build.rs src proto vendor | tar -x -C "$out/baseline"
    cp -R bench/kernel "$out/baseline/bench/"
    build base "$out/baseline"
fi
if [[ ${BUILD_ONLY:-0} != 1 ]]; then python3 bench/kernel/compare.py "$out"; fi
