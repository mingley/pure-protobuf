#!/usr/bin/env bash
# Run from the project root. No wall timing, C peer or network.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=10185649e497f2b109dba410a88e9f3a23125645
out=$(mktemp -d)
out=$(realpath "$out")
echo "Scratch $out"
export TMPDIR="$out" CARGO_TARGET_DIR="$out/target" CARGO_BUILD_JOBS=1
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1
ke=docs/evidence/kernel-packed-decode
bh=docs/evidence/kernel-byte-headers
[[ $(protoc --version) = 'libprotoc 35.1' ]]
cp "$ke/read.rs" "$out/"
# Reuse the established probe and lock. Stop before its ordinary build.
sed -e "s/c1637bccf34338f8907bb07937c2f8c1c10655c4/$base/" \
    -e '/^mkdir -p "\$out\/\$role"/,$d' "$ke/build.sh" > "$out/setup.sh"
bash "$out/setup.sh" "$out" base
mkdir "$out/bytes"
python3 -B "$bh/fixtures.py" "$out/bytes"
protoc -I"$bh" --rust_out="$out/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
for arm in base fast; do
    if [[ $arm == fast ]]; then patch -s -d "$out/arm" -p1 < "$here/borrow.patch"; fi
    mkdir "$out/$arm"
    cargo build --release --locked --offline --manifest-path "$out/probe/Cargo.toml"
    exe="$out/$arm/time"
    cp "$out/target/release/kernel-packed" "$exe"
    test "$(find "$out"/bytes -type f | wc -l)" = 37
    for input in "$out"/bytes/*; do "$exe" "$input" check; done
    for input in b256-8 s32-12 b1-8 b1-0 b1024-0 labels32; do
        cg="$out/$arm/$input.cg"
        valgrind --quiet --tool=callgrind --collect-atstart=no '--toggle-collect=*record_window*' \
            --compress-pos=no --compress-strings=no --separate-callers=32 \
            --callgrind-out-file="$cg" "$exe" "$out/bytes/$input" read 8 profile
        awk -v c="$input" '/^summary:/ && $2>0 {printf "%s %.3f\n",c,$2/8; ok=1} END {exit !ok}' "$cg"
    done > "$out/$arm.txt"
done
paste "$out/"{base,fast}.txt | awk 'BEGIN {print "input old_Ir new_Ir old/new"} {print $1,$2,$4,$2/$4}'
