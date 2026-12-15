#!/usr/bin/env bash
# Run in an isolated scratch directory prepared by reflection-short-read/build.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
side=${1:?before or after}
source=${2:?git commit}
test "$side" = before || test "$side" = after
test "$(git -C "$repo" rev-parse "$source")" = "$source"
base=c4f80cc23d9b12bcce4544ee972e0626a6f03dcd
git -C "$repo" diff --exit-code "$base" "$source" -- Cargo.toml build.rs src vendor/google ':!src/dynamic.rs'
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
mkdir -p probe/examples
if [[ $side == before ]]; then
    git -C "$repo" show "$base:pbrs-grpc/proto/channelz.fds" > channelz.fds
    git -C "$repo" show "$base:pbrs-grpc/proto/grpc_testing_test.fds" > grpc.fds
    git -C "$repo" show "$base:vendor/google/conformance_fds.bin" > google.fds
    head -c 31431 google.fds > legacy.fds
    sed '/^    for (name, keys) in \&mut cases {/i\    if roots.len() == 1 \&\& roots[0].fields_by_name.contains_key("stale") { qualified(\&mut add); }' \
        "$here/../reflection-field-maps/index.rs" > probe/examples/index.rs
    cat "$here/extra.rs" >> probe/examples/index.rs
    sed -n '/^fn clock() -> u64 {/,/^}/p' probe/src/main.rs |
        sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/examples/index.rs
    sed -e 's/reflection_screen::batch/index::batch/g' \
        -e 's/one packed ID, alternating 8 descriptors/Channelz missing field name/' \
        -e 's/256 iterations/4096 iterations/' flame.py > index_flame.py
else
    git -C "$repo" show "$source:src/dynamic.rs" > probe/pbrs-0.2.4/src/dynamic.rs
fi
git -C "$repo" show "$source:src/dynamic.rs" | cmp - probe/pbrs-0.2.4/src/dynamic.rs
mkdir "$side"
printf '%s\n' "$source" > "$side/source"
for binary in clocked metered; do
    options=()
    if [[ $binary == metered ]]; then options=(--features measure-alloc); fi
    cargo build --locked --release --manifest-path probe/Cargo.toml --example index \
        --bin reflection-screen "${options[@]}"
    cp target/release/examples/index "$side/$binary"
    cp target/release/reflection-screen "$side-$binary"
done
