#!/usr/bin/env bash
# Build both shapes from the same archive, compiler and generated schema.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=fadf9edbea8b6a7fc705a0d350c2ab9a80993f5c
consumer=src/tests/proof/codec_benchmark
revision=5f04fc691280af15cc3031f767c510c0d96578ea
prepare() {
    local sibling=$1
    [[ $sibling == bytes || $sibling == vec ]] || exit 2
    test ! -e target && test ! -e src || exit 2
    mkdir src
    git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
        tests/proof/codec_benchmark | tar -x -C src
    schema=src/proto/codec_cases.proto
    sed -n '/^message Rpc {/,/^}/p' "$schema" > rpc.proto
    sed -e 's/message Rpc {/message Rpc32 {/' -e 's/repeated int64/repeated int32/' rpc.proto >> "$schema"
    echo 'message Ids32 { repeated int32 ids = 6; }' >> "$schema"

    if [[ $sibling == bytes ]]; then
        sed -i '/^    prost_build::Config::new()/a\        .bytes([".cases.Rpc32.extra"])' "$consumer/build.rs"
    fi

    # Reuse the allocation counter, CPU timer and measured operations from PK-04ao.
    mkdir -p "$consumer/src/bin"
    {
        sed '/^fn sum(/,$d' "$consumer/src/main.rs"
        sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
        sed -n '/^fn run(/,/^}/p' "$here/../packed-runs-20261213/groups.rs"
        sed -e '/^fn main()/,$d' -e '/^    match mode {$/r '"$here/../packed-one-read-20261214/operations.rs.inc" \
            "$here/../packed-empty-wire-20261214/consumer.rs"
        if [[ $sibling == bytes ]]; then
            cat "$here/field.rs"
        else
            sed '/rpc.extra =/s/\.into();/;/' "$here/field.rs"
        fi
    } > "$consumer/src/bin/field.rs"
}

case "${1:-}" in
    old) prepare "${2:-bytes}" ;;
    new)
        test -f work.json.gz && test -x field.time && test -x field.alloc || exit 2
        mkdir old
        mv work.json.gz field.time field.alloc rpc.svg ids.svg detached.svg old/
        git -C "$repo" show "$revision:src/packed.rs" > src/src/packed.rs
        ;;
    *) echo "usage: bash build.sh old [bytes|vec] or bash build.sh new" >&2; exit 2 ;;
esac

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
args=(--locked --release --manifest-path "$consumer/Cargo.toml" --bin field)
cargo build "${args[@]}"
cp target/release/field field.time
cargo build "${args[@]}" --features allocations
cp target/release/field field.alloc
./field.time check
./field.alloc check
