#!/usr/bin/env bash
set -euo pipefail
dir=$1
base=b4c4ea10127cd63f580805c17abc98e2726a3b96
driver=docs/evidence/kernel-packed
export CARGO_TARGET_DIR="$dir/target" CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
entry="$dir/scalar/probe/src/main.rs"
sed '/^fn main()/,$d' "$driver/probe.rs" > "$entry"
cat "$driver/upb-write/write.rs" >> "$entry"
for arm in base final; do
    if [[ $arm == base ]]; then
        git show "$base:src/runtime/encode.rs" > "$dir/arm/src/runtime/encode.rs"
    else
        cp "$dir/encode.rs" "$dir/arm/src/runtime/encode.rs"
    fi
    cargo build --offline --locked --release --manifest-path "$dir/scalar/probe/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/kernel-packed" "$dir/scalar/$arm/pbrs"
done
