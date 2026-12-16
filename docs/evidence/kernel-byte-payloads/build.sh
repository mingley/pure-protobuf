#!/usr/bin/env bash
# Run from the repository root. Supply an absolute path and a build label.
set -euo pipefail
out=${1:?scratch directory}
mode=${2:?parse or clone}
[[ $out == /* && ! -e $out && ( $mode == parse || $mode == clone ) ]]
mkdir "$out"
before=eaf949585894c93a9e59e15edda4955ecea49b23
after=71f38e33caa9ab9cc59b5afba00555ca46a9d744
here=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
k=docs/evidence/kernel-packed
b=docs/evidence/kernel-byte-headers
probe=docs/evidence/kernel-packed-decode/read
if [[ $mode == clone ]]; then probe="$here/copy"; fi
[[ $(protoc --version) == 'libprotoc 35.1' ]]
mkdir -p "$out/arm" "$out/probe/src" "$out/bytes/data" "$out/numeric"
git archive "$before" Cargo.toml Cargo.lock README.md rustfmt.toml build.rs src proto vendor | tar -xf - -C "$out/arm"
gcc -std=c11 -O3 -I"$k/upb-write" -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" "$probe.c" "$UPB_LIBRARY" -lm -o "$out/peer"
tools=docs/evidence/kernel-upb-lifecycle-20261207/unknown-first
sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$tools/probe.lock" > "$out/probe/Cargo.lock"
sed -n '/^fn cpu_ns()/,/^}/p' "$tools/probe.rs" > "$out/probe/src/clock.rs"
cp docs/evidence/kernel-clone-20261207/rust/meter.rs "$out/probe/src/"
sed -n '/^\[package\]/,/^TOML$/ { /^TOML$/!p; }' "$k/replay.sh" > "$out/probe/Cargo.toml"
sed -e 's/codec_pbrs::record_window/kernel_packed::record_window/g' \
    -e "s/first read of all counts in a parsed SX Large/Batch $mode and drop/" \
    docs/evidence/sx-record-counts/flame.py > "$out/frames.py"
sed -e 's/("write", "size")/("read",)/' -e '/^PROFILE =/,+1c PROFILE = "b1-8 b2-8 b8-8 b16-8 b32-8 b256-8 b1024-8 b1-0 b16-0 b1024-0 b32-512 s8-12 s32-12 labels8 labels32 single empty scalar f2-256 mixed-256".split()' "$k/instructions.py" > "$out/profile.py"
python3 -B "$b/fixtures.py" "$out/bytes/data"
python3 -B "$k/cases.py" "$out/numeric/data"
sed -i "s/, op=op,/, op='$mode',/" "$out/profile.py"
for role in base fast; do
    if [[ $role == fast ]]; then
        git archive "$after" src/runtime | tar -xf - -C "$out/arm"
        touch "$out/arm/src/runtime/"{layout,decode}.rs
    fi
    for suite in bytes numeric;do
        d="$out/$suite"
        mkdir -p "$d/$role"
        if [[ $role == base ]]; then ln -s ../peer "$d/peer"; fi
        proto=$b
        if [[ $suite == numeric ]]; then proto=$k; fi
        protoc -I"$proto" --rust_out="$out/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
        sed -n 's/.*build_mini_table("\(.*\)");.*/\1/p' "$out/probe/src/packed.u.pb.rs" | tr -d '\n' > "$d/desc"
        for f in "$d"/data/*;do "$d/peer" "$d/desc" "$f";done
        cp "$probe.rs" "$out/probe/src/main.rs"
        for tool in time count; do
            flags=()
            if [[ $tool == count ]];then flags=(--features meter);fi
            cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" "${flags[@]}"
            cp "$out/target/release/kernel-packed" "$d/$role/$tool"
        done
        python3 -B "$out/profile.py" "$d" "$role" > "$d/$role.jsonl"
        cp "$here/heap.rs" "$out/probe/src/main.rs"
        cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml"
        cp "$out/target/release/kernel-packed" "$d/$role/heap"
        for f in "$d"/data/*;do
            stats=$("$d/$role/heap" "$f")
            echo "$(basename "$f")" "${stats//$'\n'/ }"
        done > "$d/$role.heap"
    done
done
python3 -B "$here/controls.py" prepare "$out/bytes" "$out/extras" --fields 14
(cd "$out" && sha256sum peer {bytes,numeric}/desc {bytes,numeric}/{base,fast}/{count,time,heap} > pins.sha256)
