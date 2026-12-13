#!/usr/bin/env bash
# A runtime-only consumer for the eager fixed-width path. Run after build-merge.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
ref=c3bcc6b8ac1ddc29d751bc4b2995d6d7915aeb25
test ! -e fixed && test ! -e fixed-runtime
mkdir -p fixed-runtime fixed/src
git -C "$repo" archive "$ref" Cargo.toml README.md build.rs src proto vendor |tar -x -C fixed-runtime
cp src/tests/proof/codec_benchmark/Cargo.lock fixed/
source_file=src/tests/proof/codec_benchmark/src/bin/merge.rs
{
    echo 'use std::hint::black_box;'
    sed -n '/^#\[cfg(feature = "allocations")\]/,$p' "$source_file" |
        sed 's/PackedI64/PackedFx32/g; s/VarintI64/FixedU32/g; s/7i64/7u32/; s/7, 0x80, 1/7, 0, 0, 0, 128, 0, 0, 0/; s/copied().sum()/copied().map(i64::from).sum()/'
} > fixed/src/main.rs
cat > fixed/Cargo.toml <<'TOML'
[workspace]
[package]
name = "fixed-control"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
libc = "=0.2.189"
pbrs = { path = "../fixed-runtime", default-features = false, features = ["std"] }

[features]
allocations = []

[profile.release]
lto = "thin"
codegen-units = 1
TOML
cd fixed
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
cargo metadata --offline --format-version 1 > /dev/null
python3.12 -B - <<'PY'
from pathlib import Path
import tomllib
def packages(path):
    return {(p["name"], p["version"], p["checksum"]) for p in
            tomllib.loads(Path(path).read_text())["package"] if "checksum" in p}
if not packages("Cargo.lock") <= packages("../src/tests/proof/codec_benchmark/Cargo.lock"):
    raise SystemExit("unmatched registry packages")
PY
for side in base trial; do
    if [[ "$side" == trial ]]; then
        patch --batch --fuzz=0 -p1 -d ../fixed-runtime < "$here/trial.patch"
        cmp ../fixed-runtime/src/packed.rs ../src/src/packed.rs
    fi
    for mode in time alloc; do
        flags=()
        if [[ "$mode" == alloc ]]; then flags+=(--features allocations); fi
        cargo build --locked --release "${flags[@]}"
        cp target/release/fixed-control "$side.$mode"
    done
done
