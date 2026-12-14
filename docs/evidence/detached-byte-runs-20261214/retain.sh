#!/usr/bin/env bash
# Build a separate consumer so deallocation counters cannot affect the timing runs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
consumer=src/tests/proof/codec_benchmark
{
    sed -e '/^use std::hint::black_box/d' -e '/^fn cpu_ns()/,$d' -e '/unsafe fn dealloc(.*layout: Layout) {/a\
            crate::FREED.fetch_add(layout.size(), Ordering::Relaxed);' "$consumer/src/main.rs"
    echo 'use pbrs::rt::{Bytes, encode_len_field};'
    if [[ ${2:-default} == selected ]]; then
        sed 's/widths\[0\] >= 4096/widths[0] > 0/;s/get(0).unwrap().as_bytes()/get(0).unwrap()/' "$here/retain.rs.inc"
    else
        cat "$here/retain.rs.inc"
    fi
} > "$consumer/src/bin/retain.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --features allocations --bin retain
target/release/retain > "$1/retained.csv"
