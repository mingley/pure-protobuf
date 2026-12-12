#!/usr/bin/env bash
# Build the independently linked probe from the same locked ID consumer.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
here="$study/../packed-segments-20261212"
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base=$1
name=$2
out=$PWD
mkdir "build-$name"
cd "build-$name"
source <(sed -n '/^mkdir src$/,/^export CARGO_INCREMENTAL=/p' "$here/replay.sh")
{
    sed '/^fn main()/,$d' "$consumer/src/main.rs"
    cat "$study/probe.rs"
} > "$consumer/src/bin/probe.rs"
cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin probe
cp "$CARGO_TARGET_DIR/release/probe" "$out/$name"
