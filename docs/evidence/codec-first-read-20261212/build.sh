#!/usr/bin/env bash
# Run from an empty scratch directory. Build the existing locked proof consumer.
set -euo pipefail
repo=${1:?pass the repository path}
here=$(cd "$(dirname "$0")" && pwd)
base=c0daf5a7a79777b1a077eba0e609ceac3ba1d350
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor tests/proof/codec_benchmark | tar -x -C src
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
crate=src/tests/proof/codec_benchmark
mv "$crate/src/main.rs" original.rs
{
    # Retain generated types, allocator counters, process clock and full traversals.
    sed '/^fn sum(/,$d' original.rs
    sed -n '/^fn touch_p_node(/,/^fn touch_p_rpc(/{ /^fn touch_p_rpc(/!p; }' original.rs
    cat "$here/stages.rs"
} > "$crate/src/main.rs"
cargo fetch --locked --manifest-path "$crate/Cargo.toml"
for profile in lazy owned; do
    for mode in cpu alloc; do
        features=()
        if [[ $profile == owned ]]; then features+=(--features owned-messages); fi
        if [[ $mode == alloc ]]; then features+=(--features allocations); fi
        cargo build --release --locked --offline --manifest-path "$crate/Cargo.toml" "${features[@]}"
        cp target/release/pbrs-codec-proof "$profile.$mode"
    done
done
sha256sum "$crate/Cargo.lock" "$crate"/src/main.rs *.alloc *.cpu
