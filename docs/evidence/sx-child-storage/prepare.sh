#!/usr/bin/env bash
# Create an isolated generated consumer outside the tracked source tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass an empty absolute scratch directory}
repo=$(git rev-parse --show-toplevel)
bash "$repo/docs/evidence/sx-record-decode/prepare.sh" "$out"
sed -i '/^fn main()/,$d' "$out/probe.rs"
cat "$here/children.rs" >> "$out/probe.rs"
cp "$here/layout.rs" "$out/layout.rs"
python3 -B - "$out/build.sh" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
s = p.read_text()
i = s.index('args=(--locked')
s = s[:i] + r'''
cp "$here/layout.rs" "$app/"
sed -i '/^allocations = \[\]/a inline = []\nobserve = ["pbrs/reflect"]\nstock = []' "$app/Cargo.toml"
sed -i -e 's/^fn main()/fn generate()/' \
    -e 's/\.no_reflect(true)/.safe_message_defaults(!cfg!(feature = "stock"))\n        .no_reflect(!cfg!(feature = "observe"))/' \
    -e '/^    let proto = include.join/i\    let include = schema(include);' "$app/build.rs"
echo 'include!("layout.rs");' >> "$app/build.rs"
''' + s[i:]
s = s.replace('for exe in time count; do',
              'for exe in ${EXES:-time count}; do\n    if [[ -n ${FLAGS:-} ]]; then args+=(--features "$FLAGS"); fi')
p.write_text(s)
PY
sed -i 's/SX Large, operation indicated by filename/SX slice parse and full read/' "$out/flame.py"
