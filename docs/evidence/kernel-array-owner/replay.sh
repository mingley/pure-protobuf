#!/usr/bin/env bash
# Run from repo root. Use a fresh absolute path per build.
set -euo pipefail
d=${1:?absolute output path}
[[ $d = /* ]]
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
if [[ ${2:-} == times ]]; then
    : "${CPU:?one quiet CPU}"
    for cases in ordinary bytes; do
        dest="$d/$cases"
        test ! -e "$dest/timing.jsonl"
        input=$d
        driver=docs/evidence/kernel-packed-decode/timing.py
        if [[ $cases == bytes ]]; then
            input=$dest
            driver=docs/evidence/kernel-byte-headers/bytes_timing.py
        fi
        cat /sys/fs/cgroup/cpu.stat > "$dest/pre"
        taskset -c "$CPU" python3 -B "$driver" measure "$input" > "$dest/timing.jsonl"
        cat /sys/fs/cgroup/cpu.stat > "$dest/post"
    done
    exit
fi
mkdir "$d"
: "${UPB_INCLUDE:?upb root}" "${UPB_LIBRARY:?liblibupb.a}"
candidate=df454c0a5adb15328f398a0fed91089b635ace1e
packet=docs/evidence/kernel-byte-runs
here=docs/evidence/kernel-byte-headers
ke=docs/evidence/kernel-packed-decode
echo "Scratch $d"
m="$d/bytes"
p="$d/donor"
export CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$d/target" PYTHONPATH="$d"
base=61b9ac333a13dc20ee761594c3d9d0b238ead1ab
for arm in base fast; do
    rev=$base
    if [[ $arm == fast ]]; then rev=$candidate; fi
    mkdir "$d/pin-$arm"
    git archive "$rev" src/runtime | tar -xf - -C "$d/pin-$arm"
done
select_kernel() {
    cp "$d/pin-$arm"/src/runtime/{arena,array,layout,map,decode}.rs "$d/arm/src/runtime/"
    diff -qr "$d/pin-$arm/src/runtime" "$d/arm/src/runtime"
}
mkdir -p "$m/data" "$m/probe/src" "$p/src" "$d/ordinary"
[[ $(protoc --version) == 'libprotoc 35.1' ]]
cp "$ke/read.rs" "$d/"
sed "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" "$ke/build.sh" > "$d/build.sh"
protoc -I"$here" --rust_out="$m/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
protoc -I"$here/donor" --rust_out="$p/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$m/probe/src/packed.u.pb.rs" | tr -d '\n' > "$m/desc"
sed -e '/^fn main()/,$d' -e 's/FnOnce() -> Batch/FnOnce() -> Outer/' "$here/heap.rs" > "$p/src/main.rs"
cat "$here/donor/main.rs" >> "$p/src/main.rs"
python3 -B "$here/fixtures.py" "$m/data"
mkdir -p "$d/tags/src"
protoc -I"$packet/tags" --rust_out="$d/tags/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto

gcc -O3 -std=c11 -I docs/evidence/kernel-packed/upb-write \
    -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" \
    "$ke/read.c" "$UPB_LIBRARY" -lm -o "$d/peer"
for arm in base fast; do
    if [[ $arm = fast ]]; then select_kernel; fi
    bash "$d/build.sh" "$d" "$arm"
    sed -e 's/assert_eq!(parsed.serialized_len(), data.len());/let full = std::fs::read(\&args[4]).unwrap();/' \
        -e 's/serialize().unwrap(), data/serialize().unwrap(), full/' "$ke/read.rs" > "$d/probe/src/main.rs"
    cargo build --release --offline --locked --manifest-path "$d/probe/Cargo.toml" --features meter
    cp "$d/target/release/kernel-packed" "$d/$arm/split"
    cp "$ke/read.rs" "$d/probe/src/main.rs"
    cp "$d/$arm.jsonl" "$d/ordinary/"
    cp "$d/probe"/Cargo.* "$d/tags/"
    cp "$packet/tags/main.rs" "$d/tags/src/"
    cargo run --release --offline --locked --manifest-path "$d/tags/Cargo.toml"
done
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
for arm in base fast; do
    select_kernel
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
    touch "$p/src/main.rs"
    cargo build --release --offline --locked --manifest-path "$p/Cargo.toml"
    cp "$d/target/release/kernel-packed" "$p/$arm"
    for input in b1-0 b2-0 b16-0 b1-8 b2-8 b3-8 b8-8 labels1 s1-12; do
        for n in 1 2 4 8 64 256; do
            counts=$("$p/$arm" "$m/data/$input" "$n")
            echo "$input" "$n" "$counts"
        done
    done > "$p/$arm.heap"
done
ln -s "$d/peer" "$m/peer"
(cd "$d"; sha256sum peer desc bytes/desc {,bytes/}{base,fast}/{count,time} > pins.sha256)
