#!/usr/bin/env bash
# Use the grouped consumer's single-operation clock and add the nine-byte input.
set -euo pipefail
consumer=src/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
sed -e 's/"readpairs" | "readrange"/"readpairs" | "readrange" | "readnine" | "readlarge"/' \
    "$consumer/src/main.rs" > "$consumer/src/bin/latency.rs"
for revision in "$@"; do
    cmp -s "$revision.rs" src/src/wire.rs || cp "$revision.rs" src/src/wire.rs
    cargo build --release --locked --bin latency --manifest-path "$consumer/Cargo.toml"
    cp target/release/latency "controls/$revision.latency"
done
