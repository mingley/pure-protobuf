#!/usr/bin/env bash
# Compile layout constants for the actual crate without executing target code.
set -euo pipefail
out=${1:?pass a scratch directory}
mkdir -p "$out"
cat > "$out/layout.rs" <<'RS'
#![no_std]
use core::mem::{align_of, size_of};
use pbrs::{ProtoString, Repeated, rt::LazyStr};

macro_rules! layout {
    ($size:ident, $align:ident, $ty:ty) => {
        #[no_mangle] pub static $size: [u8; size_of::<$ty>()] = [0; size_of::<$ty>()];
        #[no_mangle] pub static $align: [u8; align_of::<$ty>()] = [0; align_of::<$ty>()];
    };
}
layout!(STRING_SIZE, STRING_ALIGN, ProtoString);
layout!(LAZY_SIZE, LAZY_ALIGN, LazyStr);
layout!(REPEATED_SIZE, REPEATED_ALIGN, Repeated<LazyStr>);
RS
out=$(cd "$out" && pwd)
cp Cargo.lock "$out/Cargo.lock"
cat > "$out/Cargo.toml" <<TOML
[package]
name = "string-layout"
version = "0.0.0"
edition = "2021"
[workspace]
[lib]
path = "layout.rs"
[dependencies]
pbrs = { path = "$PWD", default-features = false }
TOML
for target in x86_64-unknown-linux-gnu thumbv7em-none-eabi; do
    feature=alloc-only
    if [[ $target == x86_64-unknown-linux-gnu ]]; then feature=std; fi
    cargo rustc --manifest-path "$out/Cargo.toml" --lib --target "$target" \
        --features "pbrs/$feature" -- -C codegen-units=1 --emit="llvm-ir=$out/$target.ll"
    python3 -B - "$out/$target.ll" <<'PY'
from pathlib import Path
import re, sys
path = Path(sys.argv[1])
fields = dict(re.findall(r'^@(\w+_(?:SIZE|ALIGN)) = .*?constant \[(\d+) x i8\]', path.read_text(), re.M))
if len(fields) != 6:
    raise ValueError(fields)
print(path.stem, *(k+"="+fields[k] for k in sorted(fields)))
PY
done
