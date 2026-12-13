#!/usr/bin/env bash
# Rebuild a consumer with no typed MergeFrom call sites at either revision.
set -euo pipefail
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
mkdir controls
for revision in base trial; do
    crate=$revision/tests/proof/codec_benchmark
    sed -e '/("pbrs", "typed")/,/("pbrs", "reuse")/{ /("pbrs", "reuse")/!d; }' \
        -e 's/{AsView, ClearAndParse, MergeFrom}/ClearAndParse/' \
        "$crate/src/bin/merge.rs" > "$crate/src/bin/control.rs"
    if grep -q '\.merge_from(' "$crate/src/bin/control.rs"; then exit 1; fi
    cargo build --locked --release --manifest-path "$crate/Cargo.toml" --bin control
    cp "$CARGO_TARGET_DIR/release/control" "controls/$revision.time"
    objcopy --dump-section ".text=controls/$revision.text" "controls/$revision.time" "controls/$revision.copy"
    for mode in wire reuse; do
        for n in 0 1 2 6; do
            "./controls/$revision.time" pbrs "$mode" "$n" 2000
        done
    done
done
cmp {base,trial}/tests/proof/codec_benchmark/src/bin/control.rs
cd controls
sha256sum *.text *.time
