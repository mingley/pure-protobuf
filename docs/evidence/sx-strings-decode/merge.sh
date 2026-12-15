#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src=${1:?pass a source root}
tmp="${CARGO_TARGET_DIR:?set an absolute scratch target directory}/strings-merge"
mkdir -p "$tmp/src"
cp "$src"/bench/sx/{Cargo.toml,Cargo.lock,build.rs} "$tmp/"
cp "$here/merge.rs" "$tmp/src/main.rs"
python3 -B - "$tmp/Cargo.toml" "$src" <<'PY'
from pathlib import Path
import json
import sys

manifest = Path(sys.argv[1])
source = json.dumps(str(Path(sys.argv[2]).resolve()))
# Keep the generated merge test from overwriting the standard SX driver
# when the caller reuses CARGO_TARGET_DIR for both Cargo projects.
for path in (manifest, manifest.with_name("Cargo.lock")):
    text = path.read_text()
    if text.count('name = "codec-pbrs"') != 1:
        raise ValueError(f"unexpected SX package in {path}")
    text = text.replace('name = "codec-pbrs"', 'name = "sx-strings-merge"')
    if path == manifest:
        text = text.replace('"../.."', source)
    path.write_text(text)
PY
cargo run --quiet --release --locked --manifest-path "$tmp/Cargo.toml"
