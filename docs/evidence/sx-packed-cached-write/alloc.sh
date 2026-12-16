#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?give a scratch directory}
role=${2:?name this build}
export CARGO_TARGET_DIR="$out/target" CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 RUSTUP_TOOLCHAIN=1.100.0
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0
mkdir -p "$out/app/src/bin"
{
    git show 3e860a7296937750d72f52c1d247d3cf78fe3ed6:tests/repeated_storage.rs |
        sed -n '1,/^#\[cfg(feature = "conformance")\]/ { /^use pbrs::Repeated;/d; /^use std::ops::DerefMut;/d; /^use std::rc::Rc;/d; /^#\[cfg(feature = "conformance")\]/!p; }'
    cat "$here/alloc.rs"
} > "$out/app/src/bin/count.rs"
cargo build --manifest-path "$out/app/Cargo.toml" --locked --offline --release --bin count
for width in 15 16 17; do
    "$out/target/release/count" "$width"
done > "$out/$role-alloc.txt"
