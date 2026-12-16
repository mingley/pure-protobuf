#!/usr/bin/env bash
# Run from the project root. No wall timing, C peer or network.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=1929fd847c050c42f748677f891c5dd6c2a7dc73
out=$(mktemp -d)
out=$(realpath "$out")
echo "Scratch $out"
export TMPDIR="$out" CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
ke=docs/evidence/kernel-packed-decode

[[ $(protoc --version) = 'libprotoc 35.1' ]]
cp "$ke/read.rs" "$out/"
# Reuse the established probe and lock. Stop before its ordinary build.
sed -e "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" \
    -e '/^mkdir -p "\$out\/\$role"/,$d' "$ke/build.sh" > "$out/setup.sh"
bash "$out/setup.sh" "$out" base
mkdir -p "$out/root/src"
protoc -I"$here" --rust_out="$out/root/src" --rust_opt=experimental-codegen=enabled,kernel=upb root.proto
cp "$here/root.rs" "$out/root/src/main.rs"
for file in Cargo.toml Cargo.lock; do
    sed 's/kernel-packed/kernel-root/g' "$out/probe/$file" > "$out/root/$file"
done
for arm in base fast; do
    if [[ $arm == fast ]]; then patch -s -F0 -d "$out/arm" -p1 < "$here/empty.patch"; fi
    mkdir "$out/$arm"
    cargo run --release --locked --offline --manifest-path "$out/root/Cargo.toml"
    for tool in time count; do
        flags=()
        if [[ $tool == count ]]; then flags=(--features meter); fi
        cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml" "${flags[@]}"
        cp "$out/target/release/kernel-packed" "$out/$arm/$tool"
    done
    test "$(find "$out/data" -type f | wc -l)" = 72
    for input in "$out"/data/*; do
        "$out/$arm/time" "$input" check
        counts=$("$out/$arm/count" "$input" read 4)
        echo "$(basename "$input") $counts"
    done > "$out/$arm.heap"
    for input in empty scalar f2-1 f3-256 negative-first varint mixed-1 mixed-256; do
        cg="$out/$arm/$input.cg"
        valgrind --quiet --tool=callgrind --collect-atstart=no '--toggle-collect=*record_window*' \
            --compress-pos=no --compress-strings=no --separate-callers=32 \
            --callgrind-out-file="$cg" "$out/$arm/time" "$out/data/$input" read 8 profile
        awk -v c="$input" '/^summary:/ && $2>0 {printf "%s %.3f\n",c,$2/8; ok=1} END {exit !ok}' "$cg"
    done > "$out/$arm.txt"
done
paste "$out/"{base,fast}.txt | awk 'BEGIN {print "input old_Ir new_Ir old/new"} {print $1,$2,$4,$2/$4}'
paste "$out/"{base,fast}.heap | awk '$1!=$5 || $2!=$6 || $3!=$7 || $4!=$8 {print "heap delta, 4 ops:", $0}'
python3 -B "$here/report.py" "$out" > "$out/results.tsv"
echo "All results in $out/results.tsv"
