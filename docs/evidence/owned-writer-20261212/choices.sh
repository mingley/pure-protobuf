#!/usr/bin/env bash
# Build only in the baseline export from varint-writes-20261212/build.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
crate=base/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3
export CARGO_PROFILE_RELEASE_DEBUG=1
mkdir -p "$crate/src/bin"
source_file=$crate/src/bin/choices.rs
sed 's/use pbrs::{Parse, Serialize};/use pbrs::Serialize;/; /^fn main()/,$d' \
    "$crate/src/main.rs" > "$source_file"
cat "$here/choices.rs" >> "$source_file"
for mode in cpu alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --release --locked --manifest-path "$crate/Cargo.toml" --bin choices "${flags[@]}"
    cp "$CARGO_TARGET_DIR/release/choices" "choices.$mode"
done
