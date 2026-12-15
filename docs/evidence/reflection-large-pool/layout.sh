#!/usr/bin/env bash
# Run in the consumer directory after restoring the current source.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cp "$here/layout.rs" probe/examples/
python3 -B - <<'PY'
from pathlib import Path
Path("pool.proto").write_text('syntax="proto3"; package study;\n' +
                              "".join(f"message T{i} {{}}\n" for i in range(4096)))
PY
protoc --descriptor_set_out=zero.fds pool.proto
cargo build --locked --manifest-path probe/Cargo.toml --release --features measure-alloc --example layout
{
    for width in 0 1 2 8 11 12; do target/release/examples/layout maps "$width"; done
    for source in register file peer; do
        for width in 0 1; do target/release/examples/layout "$source" "$width"; done
    done
} >layout.csv
