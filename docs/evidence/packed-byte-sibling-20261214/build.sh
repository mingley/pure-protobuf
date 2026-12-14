#!/usr/bin/env bash
# Run in an empty scratch directory with the repository and its history available.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=5fbd98ff32b66c64c3a52660b8d5416ecbb9f835
consumer=src/tests/proof/codec_benchmark
case "${1:-}" in
    old)
        mkdir src
        git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark | tar -x -C src
        schema=src/proto/codec_cases.proto
        sed -n '/^message Rpc {/,/^}/p' "$schema" > rpc.proto
        for msg in Rpc32 Selected; do
            sed -e "s/message Rpc {/message $msg {/" -e 's/repeated int64/repeated int32/' rpc.proto >> "$schema"
        done
        sed -i -e '/^    pbrs::codegen::Config::new()/a\        .bytes([".cases.Selected.extra"])' \
            -e '/^    prost_build::Config::new()/a\        .bytes([".cases.Rpc32.extra", ".cases.Selected.extra"])' \
            "$consumer/build.rs"
        mkdir -p "$consumer/src/bin"
        {
            # Use the same timer, allocator, validation and timed loops as PK-04ap.
            sed '/^fn sum(/,$d' "$consumer/src/main.rs"
            sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
            sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs"
            sed -e '/^fn main()/,$d' -e '/^    match mode {$/r '"$here/../packed-one-read-20261214/operations.rs.inc" \
                "$here/../packed-empty-wire-20261214/consumer.rs"
            cat "$here/consumer.rs"
        } > "$consumer/src/bin/field.rs"
        cp "$consumer/src/bin/field.rs" "$consumer/src/bin/mirror.rs"
        ;;
    new)
        test -f old/work.json.gz && test ! -e new
        git -C "$repo" show "${2:?pass the tested runtime commit}:src/packed.rs" > src/src/packed.rs
        ;;
    *) echo "usage: bash build.sh old or bash build.sh new COMMIT" >&2; exit 2 ;;
esac
mkdir "$1"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
args=(--locked --release --manifest-path "$consumer/Cargo.toml")
cargo build "${args[@]}" --bin field --bin mirror
cp target/release/field "$1/field.time"
cp target/release/mirror "$1/mirror"
cargo build "${args[@]}" --bin field --features allocations
cp target/release/field "$1/field.alloc"
for exe in field.time field.alloc mirror; do
    "$1/$exe" check
    "$1/$exe" live
done
if [[ $1 == new ]]; then
    ln -s new/field.time field.time
    ln -s new/field.alloc field.alloc
fi
