#!/usr/bin/env bash
# Generate both implementations with the locked codec proof's real build.rs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
rev=25ddd4a263d5e9b0c4f2957bcf3ab6acd7fcda2f
mkdir -- "${1:?pass a new directory}"
cd -- "$1"
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar xf -
crate=tests/proof/codec_benchmark
cp "$here/order.proto" proto/codec_cases.proto
cp "$here/order.rs" "$crate/src/main.rs"
test "$(protoc --version)" = 'libprotoc 35.1'
for choice in first last; do
    n=1
    if [[ "$choice" == last ]]; then n=3; fi
    printf '%s: %s\nmiddle: 2\n' "$choice" "$n" |
        protoc -I proto --encode=order.Envelope codec_cases.proto > "$choice.bin"
done
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
cargo run --locked --manifest-path "$crate/Cargo.toml" --bin pbrs-codec-proof
