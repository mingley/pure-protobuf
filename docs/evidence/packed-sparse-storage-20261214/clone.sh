#!/usr/bin/env bash
# Run after each build.sh command in the same scratch directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
client=src/tests/proof/codec_benchmark
case "${1:-}" in
    base|trial) test -f "sparse/$1.time" ;;
    *) exit 2 ;;
esac
cp "$here/clone.rs" "$client/src/bin/unread.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
cargo build --release --locked --bin unread --manifest-path "$client/Cargo.toml"
target/release/unread
objcopy -O binary --only-section=.text target/release/unread "sparse/$1.text"
sha256sum "sparse/$1.text"
