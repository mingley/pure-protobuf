#!/usr/bin/env bash
# Link exactly the same two libraries and driver with 64-byte function alignment.
set -euo pipefail
mkdir aligned
for arm in base candidate; do
    source dependencies.sh "$arm"
    sha256sum -c "$arm/runtime.sha256"
    rustc "${opts[@]}" -C lto=thin -Cllvm-args=-align-all-functions=6 --crate-name pbrs_codec_proof \
        --extern pbrs="lib$arm.rlib" --extern prost="$(lib prost)" --extern libc="$(lib libc)" \
        --extern serde_json="$(lib serde_json)" -o "aligned/$arm.time" driver.rs
    sha256sum "aligned/$arm.time"
done
