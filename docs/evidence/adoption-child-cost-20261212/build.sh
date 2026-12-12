#!/usr/bin/env bash
# Run from an empty scratch directory. No edits to the caller's checkout.
set -euo pipefail
repo=${1:?provide the repository path}
here=$(cd "$(dirname "$0")" && pwd)
base=47412e72ffb9184fee0a6bdbf272a94b969e7e1f
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    bench/devloop/adoption protobuf-tonic tests/proof/codec_benchmark | tar -x -C src
crate=src/bench/devloop/adoption
# Reuse the proof consumer's allocator and process clock. libc is already locked.
sed -i '/^\[features\]/a allocations = []\nowned = []
        /^\[dependencies\]/a libc = "=0.2.189"' "$crate/Cargo.toml"
sed -i '/^name = "pbrs-adoption-corpus"$/,/^]$/ { /^dependencies = \[$/a\ "libc",
}' "$crate/Cargo.lock"
sed -i '/^    pbrs::codegen::Config::new()$/!b
        n
        /out_dir(\&pbrs_out)/i\        .owned_message_fields(cfg!(feature = "owned"))
' "$crate/build.rs"
grep -F 'owned_message_fields' "$crate/build.rs"
{
    sed -n '/^#\[cfg(feature = "allocations")\]$/,/^fn sum(/{ /^fn sum(/!p; }' \
        src/tests/proof/codec_benchmark/src/main.rs
    cat "$here/driver.rs"
} > "$crate/src/bin/child-cost.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
export CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_DEBUG=1
cargo metadata --manifest-path "$crate/Cargo.toml" --locked --format-version 1 --no-deps >/dev/null
for mode in cpu alloc; do
    for profile in lazy owned; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        if [[ $profile == owned ]]; then flags+=(--features owned); fi
        cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin child-cost "${flags[@]}"
        cp target/release/child-cost "$profile.$mode"
        ./"$profile.$mode" codec.adoption.pbrs.query.d4.v6.read_all 5
    done
done
sha256sum "$crate/Cargo.lock" "$crate/src/bin/child-cost.rs" *.cpu *.alloc
