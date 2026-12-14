#!/usr/bin/env bash
# Run in the scratch directory created by build.sh. Only edit its exported copy.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
consumer=src/tests/proof/codec_benchmark
test -f build-reader.sh && test -f "$consumer/src/bin/getter.rs" || exit 2
case "$1" in
    base) out=base ;;
    trial) out=trial/trial ;;
    *) exit 2 ;;
esac
# Reuse the same generated types and scoped allocator as the proof binary.
{
    sed '/^fn cpu_ns()/,$d' "$consumer/src/main.rs"
    cat "$here/phases.rs"
} > "$consumer/src/bin/packed-phases.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
cargo run --release --locked --features allocations --manifest-path "$consumer/Cargo.toml" \
    --bin packed-phases > "$out-stages.csv"
