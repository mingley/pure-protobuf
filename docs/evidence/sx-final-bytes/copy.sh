#!/usr/bin/env bash
# Run from the base or trial checkout with an absolute scratch target.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app="${CARGO_TARGET_DIR:?}/copy-probe"
[[ $app == /* ]]
mkdir -p "$app/src"
cp bench/sx/{Cargo.toml,Cargo.lock,build.rs} "$app/"
cp "$here/copy.rs" "$app/src/main.rs"
python3 -B - "$app" <<'PY'
import json,sys
from pathlib import Path
for name in ("Cargo.lock","Cargo.toml"):
    p = Path(sys.argv[1]) / name
    s = p.read_text().replace('name = "codec-pbrs"', 'name = "sx-copy-probe"')
    p.write_text(s.replace('"../.."', json.dumps(str(Path.cwd()))))
PY
cargo run --locked --release --manifest-path "$app/Cargo.toml" --features pbrs/copy-counts
