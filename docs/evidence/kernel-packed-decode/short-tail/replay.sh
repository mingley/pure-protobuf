#!/usr/bin/env bash
# Run from the repository root with protoc 35.1 and the pinned upb sources.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior=docs/evidence/kernel-packed-decode
dir=${1:?new absolute scratch directory}
[[ $dir = /* && ! -e $dir && $(protoc --version) == "libprotoc 35.1" ]]
inc=${UPB_INCLUDE:?path to the protobuf 4.35.1-release libupb source directory}
base=1179b6618e3cb5da6f0cdbe59be47549ee31d46b
fast=a1d77f9048d9c243cdc1148f8776539859ee1232
export CARGO_TARGET_DIR="$dir/target" CARGO_BUILD_JOBS=1 PYTHONPATH="$dir" PYTHONDONTWRITEBYTECODE=1
mkdir -p "$dir/extra/src"
(cd "$inc" && sha256sum --check "$OLDPWD/docs/evidence/kernel-indexed-set/upb.sha256")
flags=(-O3 -DNDEBUG -std=c11 -I"$inc" -I"$inc/third_party/utf8_range")
gcc "${flags[@]}" -c "$inc/upb/upb.c" -o "$dir/upb.o"
gcc "${flags[@]}" -c "$inc/third_party/utf8_range/utf8_range.c" -o "$dir/utf8.o"
gcc "${flags[@]}" -I docs/evidence/kernel-packed/upb-write "$prior/read.c" \
    "$dir/upb.o" "$dir/utf8.o" -lm -o "$dir/peer"
cp "$prior/read.rs" "$dir/"
sed "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" "$prior/build.sh" > "$dir/build.sh"
protoc -I"$prior/varint" --rust_out="$dir/extra/src" \
    --rust_opt=experimental-codegen=enabled,kernel=upb numbers.proto
cp "$prior/varint/numbers.rs" "$dir/extra/src/main.rs"
for arm in base fast; do
    if [[ $arm == fast ]]; then
        git show "$fast:src/runtime/decode.rs" > "$dir/arm/src/runtime/decode.rs"
    fi
    bash "$dir/build.sh" "$dir" "$arm"
    # Check split and overlong inputs against canonical output.
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$prior/read.rs" > "$dir/probe/src/main.rs"
    cargo build --release --locked --offline --manifest-path "$dir/probe/Cargo.toml" --features meter
    cp "$dir/target/release/kernel-packed" "$dir/$arm/split"
    cp "$prior/read.rs" "$dir/probe/src/main.rs"
    cp "$dir/probe/Cargo.toml" "$dir/probe/Cargo.lock" "$dir/extra/"
    cargo run --release --locked --offline --manifest-path "$dir/extra/Cargo.toml"
done
for input in "$dir/data/"*; do "$dir/peer" "$dir/desc" "$input"; done
python3 "$prior/split.py" "$dir" > "$dir/split.txt"
python3 "$here/edge.py" "$dir" > "$dir/edge.json"

widths="$dir/widths"
mkdir -p "$widths"/{base,fast,data}
for exe in base/time fast/time base/count fast/count peer desc; do
    ln -s "$dir/$exe" "$widths/$exe"
done
cp "$dir/data"/{varint,negative-first,long-pair,small-long-pair} "$widths/data/"
python3 "$here/widths.py" prepare "$widths"
sed 's/if src.name in PROFILE:/if src.is_file():/' "$dir/profile.py" > "$dir/all.py"
for arm in base fast; do
    python3 "$dir/all.py" "$widths" "$arm" > "$widths/$arm.jsonl"
done
if [[ ${2:-} == --check ]]; then
    python3 "$here/check.py" "$dir" --profiles
    exit
fi
capture() {
    cat /sys/fs/cgroup/cpu.stat > "$1/pre"
    taskset -c "${CPU:?one quiet CPU}" python3 "$2" measure "$1" > "$1/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$1/post"
}
capture "$widths" "$here/widths.py"
capture "$dir" "$prior/timing.py"
python3 "$here/check.py" "$dir"
