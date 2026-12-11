#!/usr/bin/env bash
# Standalone reproduction from a checkout containing 05e1321. Run in a clean scratch directory.
set -euo pipefail
sha=05e1321f40036d9aef872476e5dc328a89163984
repo=${1:?pass the repository path from a clean scratch directory}
mkdir src
git -C "$repo" archive "$sha" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark | tar -x -C src
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
manifest=src/tests/proof/codec_benchmark/Cargo.toml
entry=src/tests/proof/codec_benchmark/src/main.rs
cargo fetch --manifest-path "$manifest" --locked
cp "$entry" main.rs.orig
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed -n '/^fn touch_p_node(/,/^fn touch_p_rpc(/{ /^fn touch_p_rpc(/!p; }' main.rs.orig
    cat nested.rs
} > "$entry"
for variant in base new
do
    if [ "$variant" = new ]
    then
        (cd src && git apply ../candidate.patch)
    fi
    for feature in '' allocations
    do
        opts=()
        if [ "$feature" = allocations ]
        then
            opts=(--features allocations)
        fi
        cargo build --release --locked --offline --manifest-path "$manifest" "${opts[@]}"
        name=$variant${feature:+.alloc}
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$name"
        ./"$name" node4 pbrs 1000
        sha256sum "$name" "$entry" src/src/lazy.rs "$manifest" src/tests/proof/codec_benchmark/Cargo.lock
        find target/release/build -path "*/out/pbrs/codec_cases.rs" -o -path "*/out/prost/cases.rs" | sort | xargs sha256sum
    done
done
