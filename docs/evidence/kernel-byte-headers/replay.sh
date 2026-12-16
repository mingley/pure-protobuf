#!/usr/bin/env bash
# Run from the repository root with the UK-07f offline toolchain.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
ke=docs/evidence/kernel-packed-decode
d=$(mktemp -d)
echo "Scratch $d"
m="$d/bytes"
p="$d/donor"
export CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$d/target" PYTHONPATH="$d"
base=5dda141618931513edd161b4017a2841d847e750
src=src/runtime/arena.rs
mkdir -p "$m/data" "$m/probe/src" "$p/src" "$d/ordinary"
[[ $(protoc --version) == 'libprotoc 35.1' ]]
git show "$base:$src" > "$d/base.rs"
for arm in single pair; do
    patch --silent -o "$d/$arm.rs" "$d/base.rs" < "$here/$arm.patch"
done
printf '%s  %s\n' dc4d600a091189119336c513cf9f7ac49421a8ca0a0dc72a88d8a40e956ccb40 "$d/pair.rs" | sha256sum -c -
cp "$ke/read.rs" "$d/"
sed "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" "$ke/build.sh" > "$d/build.sh"
protoc -I"$here" --rust_out="$m/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
protoc -I"$here/donor" --rust_out="$p/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$m/probe/src/packed.u.pb.rs" | tr -d '\n' > "$m/desc"
sed -e '/^fn main()/,$d' -e 's/FnOnce() -> Batch/FnOnce() -> Outer/' "$here/heap.rs" > "$p/src/main.rs"
cat "$here/donor/main.rs" >> "$p/src/main.rs"
python3 -B "$here/fixtures.py" "$m/data"
if [[ ${1:-} = --prepare ]]; then exit; fi

: "${UPB_INCLUDE:?directory containing upb/upb.h and third_party/utf8_range}"
: "${UPB_LIBRARY:?path to liblibupb.a}"
gcc -O3 -std=c11 -I docs/evidence/kernel-packed/upb-write \
    -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$ke/read.c" "$UPB_LIBRARY" -lm -o "$d/peer"
for arm in base pair; do
    if [[ $arm = pair ]]; then cp "$d/$arm.rs" "$d/arm/$src"; fi
    bash "$d/build.sh" "$d" "$arm"
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$ke/read.rs" > "$d/probe/src/main.rs"
    cargo build --release --offline --locked --manifest-path "$d/probe/Cargo.toml" --features meter
    cp "$d/target/release/kernel-packed" "$d/$arm/split"
    cp "$ke/read.rs" "$d/probe/src/main.rs"
    cp "$d/$arm.jsonl" "$d/ordinary/"
done
ln -s pair "$d/fast"
python3 -B "$ke/split.py" "$d" > "$d/ordinary/split.txt"
for dir in "$d" "$m"; do
    for input in "$dir/data/"*; do "$d/peer" "$dir/desc" "$input"; done
done

cp "$d/probe"/Cargo.* "$m/probe/"
cp "$d/probe"/Cargo.* "$p/"
sed -i 's|path="../arm"|path="../../arm"|' "$m/probe/Cargo.toml"
cp "$d/probe/src"/{meter.rs,clock.rs} "$m/probe/src/"
cp "$d/frames.py" "$m/"
sed '/^PROFILE =/,+1c PROFILE = "b1-8 b2-8 b4-8 b5-8 b8-8 b9-8 b16-8 b32-8 b64-8 b256-8 b1024-8 b1-0 b16-0 b1024-0 b1-512 b32-512 s1-12 s8-12 s32-12 labels1 labels8 labels32 single empty".split()' "$d/profile.py" > "$m/profile.py"
for arm in base single pair; do
    cp "$d/$arm.rs" "$d/arm/$src"
    mkdir -p "$m/$arm"
    cp "$ke/read.rs" "$m/probe/src/main.rs"
    for kind in time count; do
        args=()
        if [[ $kind = count ]]; then args=(--features meter); fi
        cargo build --release --offline --locked --manifest-path "$m/probe/Cargo.toml" "${args[@]}"
        cp "$d/target/release/kernel-packed" "$m/$arm/$kind"
    done
    PYTHONPATH="$m" python3 -B "$m/profile.py" "$m" "$arm" > "$m/$arm.jsonl"
    cp "$here/heap.rs" "$m/probe/src/main.rs"
    cargo build --release --offline --locked --manifest-path "$m/probe/Cargo.toml"
    cp "$d/target/release/kernel-packed" "$m/$arm/heap"
    for input in "$m/data/"*; do
        counts=$("$m/$arm/heap" "$input")
        echo "$(basename "$input")" "${counts//$'\n'/ }"
    done > "$m/$arm.heap"
    if [[ $arm = single ]]; then continue; fi
    touch "$p/src/main.rs"
    cargo build --release --offline --locked --manifest-path "$p/Cargo.toml"
    cp "$d/target/release/kernel-packed" "$p/$arm"
    for input in b1-8 b2-8 b3-8 b8-8 labels1 s1-12; do
        for n in 1 2 4 8 64 256; do
            counts=$("$p/$arm" "$m/data/$input" "$n")
            echo "$input" "$n" "$counts"
        done
    done > "$p/$arm.heap"
done
python3 -B "$here/check.py" "$d"
if [[ ${1:-} = --check ]]; then exit; fi

: "${CPU:?a quiet CPU}"
ln -s pair "$m/fast"
ln -s "$d/peer" "$m/peer"
capture() {
    local from=$1 to=$2
    shift 2
    mkdir -p "$to"
    cat /sys/fs/cgroup/cpu.stat > "$to/pre"
    taskset -c "$CPU" python3 -B "$@" measure "$from" > "$to/timing.jsonl"
    cat /sys/fs/cgroup/cpu.stat > "$to/post"
    python3 -B "$@" "$to"
}
capture "$d" "$d/ordinary" "$ke/timing.py"
capture "$m" "$m" "$here/bytes_timing.py"
capture "$d" "$d/ordinary/focus" "$ke/timing.py" --focus
capture "$m" "$m/focus" "$here/bytes_timing.py" --focus
