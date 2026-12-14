#!/usr/bin/env bash
# In the build directory, check the extra field on the actual full fixture.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
consumer=src/tests/proof/codec_benchmark
field="$consumer/src/bin/field.rs"
test "$(grep -c '^    let canonical = rpc.encode_to_vec();$' "$field")" = 1
sed '/^    let canonical = rpc.encode_to_vec();$/r '"$here/extra.rs.inc" \
    "$field" > "$consumer/src/bin/verify.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
cargo build --locked --release --manifest-path "$consumer/Cargo.toml" --bin verify
for n in 0 16; do
    target/release/verify pbrs rpc sharefullforward "$n" 1 >/dev/null
done
