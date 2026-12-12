#!/usr/bin/env bash
# Run in the standalone writer directory containing the generated packet.rs.
set -euo pipefail
repo=${1:?runtime checkout}
libc=${2:?path to the codec proof release libc rlib}
here=$(cd "$(dirname "$0")" && pwd)
target=$(cargo metadata --manifest-path "$repo/Cargo.toml" --format-version 1 --no-deps |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
# Reuse the proof's counters, clock and loop with the standalone Id message.
{
    echo 'use pbrs::{Parse, Serialize}; use std::hint::black_box;'
    echo 'mod p { include!("packet.rs"); }'
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/d; p; }' \
        "$repo/tests/proof/codec_benchmark/src/main.rs"
    sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
        "$here/../repeated-extend-20261212/append.rs"
    cat "$here/unknown.rs"
} > driver.rs
args=()
while read -r dir; do
    args+=(-L "dependency=$dir")
done < <(find "$target/release" -name 'lib*' -type f -printf '%h\n' | sort -u)
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--cfg 'feature="allocations"'); fi
    rustc --edition 2024 -O --extern "pbrs=$target/release/libpbrs.rlib" \
        --extern "libc=$libc" "${args[@]}" "${flags[@]}" driver.rs -o "$mode"
    for shape in none one many groups; do
        for op in size owned reused; do
            "./$mode" "$op" "$shape" 3
        done
    done
done
