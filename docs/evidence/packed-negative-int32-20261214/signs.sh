#!/usr/bin/env bash
# In a scratch build, change only the generated fixture's input pattern.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
consumer=src/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
args=(--locked --release --manifest-path "$consumer/Cargo.toml" --bin signs)
sed '/^    let mut ids = ids;$/r '"$here/signs.rs.inc" "$consumer/src/bin/field.rs" > "$consumer/src/bin/signs.rs"
mkdir -p "signs/$1"
cargo build "${args[@]}"
cp target/release/signs "signs/$1/field.time"
cargo build "${args[@]}" --features allocations
cp target/release/signs "signs/$1/field.alloc"
cd "signs/$1"
python3 -B "$here/negative.py" signs collect --profile
