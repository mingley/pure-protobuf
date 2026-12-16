set -euo pipefail
mkdir -p alloc/src
cat >alloc/Cargo.toml <<'MANIFEST'
[package]
name = "packed-split-alloc"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
pbrs = { path = "../src", default-features = false, features = ["alloc-only"] }
MANIFEST
cat >alloc/src/lib.rs <<'RS'
#![no_std]

use pbrs::{Repeated, rt::PackedFx32};

pub fn replace_and_append() -> bool {
    let mut field = PackedFx32::from_repeated(Repeated::from_vec((1..3).collect()));
    let before = field.packed_bytes().map(<[u8]>::len);
    field.push(3);
    before == Some(8) && field.packed_bytes().map(<[u8]>::len) == Some(12)
}
RS
cp src/tests/proof/codec_benchmark/Cargo.lock alloc/
export CARGO_TARGET_DIR="$PWD/alloc/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
cargo build --offline --target thumbv7em-none-eabi --manifest-path alloc/Cargo.toml --lib
