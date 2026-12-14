#!/usr/bin/env bash
# Run from a new scratch directory. Keep the counting allocator out of pbrs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=a1d114b599831af7d52c72cc8fd7ccbf6c557cc4
consumer=src/tests/proof/codec_benchmark
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
cat >> src/proto/codec_cases.proto <<'PROTO'
message Kid { uint32 seq = 1; string note = 2; }
message Batch {
  repeated Kid low = 1;
  bytes extra = 9;
  repeated Kid high = 48;
}
PROTO
sed -i '/^    prost_build::Config::new()/a\        .bytes([".cases.Batch.extra"])' "$consumer/build.rs"
mkdir -p "$consumer/src/bin"
# Count returned layouts as well as successful requests. Realloc replaces the
# old layout even when the allocator can reuse its address.
sed -e '/^fn cpu_ns(/,$d' \
    -e '/pub static BYTES:/a\    pub static RELEASED: AtomicU64 = AtomicU64::new(0);' \
    -e '/BYTES.fetch_add(new as u64/a\                RELEASED.fetch_add(old.size() as u64, Ordering::Relaxed);' \
    -e '/unsafe fn dealloc(/a\            if ENABLED.load(Ordering::Relaxed) { RELEASED.fetch_add(layout.size() as u64, Ordering::Relaxed); }' \
    -e '/BYTES.store(0,/a\        RELEASED.store(0, Ordering::SeqCst);' \
    "$consumer/src/main.rs" > "$consumer/src/bin/clear.rs"
cat "$here/clear.rs.inc" >> "$consumer/src/bin/clear.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
cargo build --locked --release --manifest-path "$consumer/Cargo.toml" --features allocations --bin clear
