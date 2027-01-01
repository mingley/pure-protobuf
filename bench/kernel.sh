#!/usr/bin/env bash
# Compare the Google-generated Rust API and C upb. Pass a git revision to
# include an earlier Rust kernel with the same drivers and generated code.
# Pass --fixed-kernel instead to measure the kernel of that feature, with the
# default one in the place of the earlier kernel.
# Use --test instead of a revision to run only the generated consumer tests.
# Arguments after it go to Cargo, such as --features fixed-kernel.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?new absolute output directory}
[[ $out == /* && ! -e $out ]] || { echo 'Choose a new absolute path' >&2; exit 1; }
# The generated ownership tests need protoc and Rust only.
prepare() {
    local role=$1 root=$2 generated=$3
    rustc --edition=2021 "$root/scripts/prepare-rust-out.rs" -o "$out/prepare-$role"
    "$out/prepare-$role" "$generated"
}
if [[ ${2:-} == --test ]]; then
    case $(protoc --version) in
        'libprotoc 35.1'|'libprotoc 36.1') ;;
        *) echo 'Use protoc 35.1 or 36.1' >&2; exit 1 ;;
    esac
else
    [[ $(protoc --version) == 'libprotoc 35.1' ]] || { echo 'Use protoc 35.1' >&2; exit 1; }
fi

mkdir -p "$out/protos"
protoc -Ibench/kernel --rust_out="$out/protos" --rust_opt=experimental-codegen=enabled,kernel=upb batch.proto
# Compile schema families separately because the two GoogleMessage1s
# have the same Rust identifier.
export RECORDS="$out/protos/records"
for file in message1_proto2 message1_proto3 message2; do
    mkdir -p "$RECORDS/$file"
    protoc -Ibench/corpora/google-messages/protos --rust_out="$RECORDS/$file" \
        --rust_opt=experimental-codegen=enabled,kernel=upb "benchmarks/$file.proto"
done
protoc -Ibench/corpora/grpc-testing/protos --rust_out="$RECORDS" \
    --rust_opt=experimental-codegen=enabled,kernel=upb src/proto/grpc/testing/messages.proto
export BATCH_RS="$out/protos/generated.rs" CARGO_TARGET_DIR="$out/target"
if [[ ${2:-} == --test ]]; then
    prepare current . "$out/protos"
    exec cargo test --locked --manifest-path bench/kernel/Cargo.toml --features records --test verified "${@:3}"
fi

bash scripts/fetch-protobuf.sh
if [[ -z ${UPB_INCLUDE:-} ]]; then
    UPB_INCLUDE=$(cargo metadata --locked --format-version 1 --manifest-path bench/kernel/Cargo.toml --all-features |
        python3 -c 'from pathlib import Path
import json, sys
p, = (p for p in json.load(sys.stdin)["packages"] if p["name"] == "protobuf")
print(Path(p["manifest_path"]).parent / "libupb")')
fi
protoc -Ibench/corpora/google-messages/protos -Ibench/corpora/grpc-testing/protos \
    --descriptor_set_out="$out/records.pb" benchmarks/message1_proto{2,3}.proto \
    benchmarks/message2.proto src/proto/grpc/testing/messages.proto
{
    git rev-parse HEAD
    rustc -Vv
    gcc --version | head -1
    protoc --version
    git -C third_party/protobuf rev-parse HEAD
    sha256sum "$UPB_INCLUDE/upb/upb.c" "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c"
} > "$out/versions.txt"

flags=(-O3 -DNDEBUG -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range")
gcc -std=c99 "${flags[@]}" -DUPB_BUILD_API=1 -c "$UPB_INCLUDE/upb/upb.c" -o "$out/upb.o"
gcc -std=c99 "${flags[@]}" -c "$UPB_INCLUDE/third_party/utf8_range/utf8_range.c" -o "$out/utf8.o"
for suffix in '' -alloc; do
    gcc -std=c11 "${flags[@]}" ${suffix:+-DCOUNT} bench/kernel/peer.c "$out"/{upb,utf8}.o -lm -o "$out/upb$suffix"
done

cmake -S bench/kernel -B "$out/fast" -DCMAKE_C_COMPILER=gcc -DCMAKE_BUILD_TYPE=Release \
    -Dprotobuf_SOURCE_DIR="$PWD/third_party/protobuf" -DCMAKE_RUNTIME_OUTPUT_DIRECTORY="$out"
cmake --build "$out/fast" --parallel "${CARGO_BUILD_JOBS:-2}"

build() {
    local role=$1
    local root=$2
    local features=records${3:+,$3}
    if [[ -f "$root/src/codegen/rust_out.rs" ]]; then
        # Each kernel must adapt the stock output with its own proxy hooks.
        local adjusted="$out/adjusted-$role"
        cp -R "$out/protos" "$adjusted"
        prepare "$role" "$root" "$adjusted"
        local -x RECORDS="$adjusted/records" BATCH_RS="$adjusted/generated.rs"
    fi
    for suffix in '' -alloc; do
        cargo build --locked --release --bins --features "$features${suffix:+,count}" \
            --manifest-path "$root/bench/kernel/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/$role$suffix"
        cp "$CARGO_TARGET_DIR/release/records" "$out/records-$role$suffix"
    done
}
if [[ ${2:-} == --fixed-kernel ]]; then
    build base .
    build current . fixed-kernel
    echo 'current has the fixed-kernel feature, base does not' >> "$out/versions.txt"
else
    build current .
fi
cargo build --locked --release --bins --no-default-features --features records,google \
    --manifest-path bench/kernel/Cargo.toml
cp "$CARGO_TARGET_DIR/release/kernel-bench" "$out/google"
cp "$CARGO_TARGET_DIR/release/records" "$out/records-google"
if [[ -n ${2:-} && $2 != --fixed-kernel ]]; then
    git rev-parse --verify "$2^{commit}" >> "$out/versions.txt"
    mkdir -p "$out/baseline/bench"
    git archive "$2" Cargo.toml Cargo.lock README.md build.rs src proto vendor | tar -x -C "$out/baseline"
    if [[ -f "$out/baseline/src/codegen/rust_out.rs" ]]; then
        git archive "$2" scripts/prepare-rust-out.rs | tar -x -C "$out/baseline"
    fi
    cp -R bench/kernel "$out/baseline/bench/"
    build base "$out/baseline"
fi
# PEERS names a recent clang, to compare with newer C upb releases too.
if [[ -n ${PEERS:-} ]]; then read -ra words <<< "$PEERS"; bash bench/kernel/peers.sh "$out" "${words[@]}"; fi
if [[ ${BUILD_ONLY:-0} != 1 ]]; then python3 bench/kernel/compare.py "$out"; fi
