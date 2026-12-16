#!/usr/bin/env bash
# Extend the verified sparse-write build with the same timer for a dense schema.
set -euo pipefail
here=docs/evidence/kernel-packed
dir=${1:?absolute directory prepared by sparse/replay.sh}
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$dir/target"
cmp <(git show fc374543f20730088cb8b92a242a9b6b9cf033dc:src/runtime/encode.rs) "$dir/encode.rs"
# Reuse the scalar probe's generated code, leaving its binary and source intact.
mkdir "$dir/sizing"
cp -r "$dir/scalar/probe" "$dir/sizing/"
cp -r "$dir/arm" "$dir/sizing/"
sed -i 's@path="../../arm"@path="../arm"@' "$dir/sizing/probe/Cargo.toml"
{
    sed '/^fn main()/,$d' "$here/probe.rs"
    cat "$here/control.rs"
} >"$dir/sizing/probe/src/main.rs"
for arm in base final; do
    rev=2f75b7a57c42e80085072546963e6cc5d0798a47
    if [[ $arm = final ]]; then rev=fc374543f20730088cb8b92a242a9b6b9cf033dc; fi
    git show "$rev:src/runtime/encode.rs" >"$dir/sizing/arm/src/runtime/encode.rs"
    cargo build --release --locked --offline --manifest-path "$dir/sizing/probe/Cargo.toml"
    cp "$CARGO_TARGET_DIR/release/kernel-packed" "$dir/scalar/$arm/control"
done
