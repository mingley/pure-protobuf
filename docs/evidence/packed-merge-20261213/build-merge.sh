#!/usr/bin/env bash
# Run after build.sh for the same side, before building the next one.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
    base|trial) ;;
    *) echo "Usage: build-merge.sh base|trial" >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
consumer=src/tests/proof/codec_benchmark
{
    sed '/^fn sum(/,$d; /^use pbrs/d; /^use prost/d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" |sed '$d'
    sed -n '/^fn run(/,/^fn main()/p' "$here/../packed-runs-20261213/groups.rs" |sed '$d'
    cat "$here/merge.rs"
} > "$consumer/src/bin/merge.rs"
mkdir -p merge
for mode in time alloc; do
    flags=()
    if [[ "$mode" == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin merge --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/merge "merge/$1.$mode"
done
