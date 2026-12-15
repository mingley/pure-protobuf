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
import json,sys
p=Path(sys.argv[1])
p.write_text(p.read_text().replace('"../.."',json.dumps(str(Path(sys.argv[2]).resolve()))))
PY
cargo run --quiet --release --locked --manifest-path "$tmp/Cargo.toml"
