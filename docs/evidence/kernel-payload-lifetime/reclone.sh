#!/usr/bin/env bash
# Run in the repository root. Each revision gets its own probe and target.
set -euo pipefail
out=${1:?absolute scratch directory}
rev=${2:?revision}
[[ $out == /* && ! -e $out ]]
mkdir -p "$out/arm" "$out/probe/src"
git archive "$rev" Cargo.toml Cargo.lock README.md rustfmt.toml build.rs src proto vendor | tar -xf - -C "$out/arm"
k=docs/evidence/kernel-packed
b=docs/evidence/kernel-byte-headers
probe=docs/evidence/kernel-byte-payloads
tools=docs/evidence/kernel-upb-lifecycle-20261207/unknown-first
sed 's/name = "unknown-storage"/name = "kernel-packed"/' "$tools/probe.lock" > "$out/probe/Cargo.lock"
sed -n '/^\[package\]/,/^TOML$/ { /^TOML$/!p; }' "$k/replay.sh" > "$out/probe/Cargo.toml"
protoc -I"$b" --rust_out="$out/probe/src" --rust_opt=experimental-codegen=enabled,kernel=upb packed.proto
sed '/^    drop(copy);/c\    let again = copy.clone(); assert_eq!(again.serialize().unwrap(), data); drop(again);' "$probe/heap.rs" |
    sed '/^    measure(|| original.clone());/a\    measure(|| copy.clone());' > "$out/probe/src/main.rs"
CARGO_TARGET_DIR="$out/target" cargo build -q -j1 --release --offline --locked --manifest-path "$out/probe/Cargo.toml"
python3 -B - "$out" <<'PY'
import subprocess
import sys
from pathlib import Path
out = Path(sys.argv[1])
src = out/"data"
for width in (1, 2, 3, 5, 7, 8, 9, 11, 16, 32):
    for offset in range(width):
        src.write_bytes(b"".join(b"\x0a\x08" + ((i+offset)//width).to_bytes(8, "little")
                                 for i in range(1024)))
        result = subprocess.check_output([out/"target/release/kernel-packed", src], text=True)
        first, second = [line.split() for line in result.splitlines()[1:]]
        print(width, offset, *first, *second)
PY
