#!/usr/bin/env bash
# Run after both archives have been built. Reuse their generated messages.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
for variant in base candidate; do
    crate=$variant/tests/proof/codec_benchmark
    mkdir "$crate/src/bin"
    source_file=$crate/src/bin/mixed.rs
    sed 's/use pbrs::{Parse, Serialize};/use pbrs::Serialize;/; /^fn main()/,$d' "$crate/src/main.rs" > "$source_file"
    cat "$here/mixed.rs" >> "$source_file"
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin mixed
    cp "$CARGO_TARGET_DIR/release/mixed" "$variant.mixed"
    rm "$source_file"
    rmdir "$crate/src/bin"
done
sha256sum base.mixed candidate.mixed
