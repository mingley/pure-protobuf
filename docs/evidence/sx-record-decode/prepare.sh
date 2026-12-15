#!/usr/bin/env bash
# Reuse the locked SX consumer, proof allocator and timer from PK-33.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src="$(git rev-parse --show-toplevel)/docs/evidence/sx-record-counts"
out=${1:?pass an empty scratch directory}
mkdir -p "$out"
{
    sed -n '/^#\[inline(never)\]/,/^fn main()/{ /^fn main()/!p; }' "$src/probe.rs"
    cat "$here/large.rs"
} > "$out/probe.rs"
sed -e 's/first read of all counts in a parsed SX Large/SX Large, operation indicated by filename/' \
    -e 's/codec_pbrs::/sx_large_decode::/g' "$src/flame.py" > "$out/flame.py"

# Give the probe its own target name. Count replaced blocks as freed
# in the allocation build. The timing build uses the default allocator.
python3 -B - "$src/build.sh" "$out/build.sh" <<'PY'
from pathlib import Path
import sys
s = Path(sys.argv[1]).read_text().replace("/record-probe", "/large-probe")
start = "args=(--locked"
assert s.count(start) == 1
extra = r'''sed -i 's/^name = "codec-pbrs"$/name = "sx-large-decode"/' "$app"/{Cargo.toml,Cargo.lock}
    sed -i '
        /pub static BYTES:/a\    pub static FREED: AtomicU64 = AtomicU64::new(0);
        /BYTES.store(0,/a\        FREED.store(0, Ordering::SeqCst);
        /BYTES.fetch_add(new as/a\                FREED.fetch_add(old.size() as u64, Ordering::Relaxed);
        /unsafe fn dealloc(/a\            if ENABLED.load(Ordering::Relaxed) { FREED.fetch_add(layout.size() as u64, Ordering::Relaxed); }
    ' "$app/src/main.rs"
'''
s = s.replace(start, extra + start).replace("/release/codec-pbrs", "/release/sx-large-decode")
Path(sys.argv[2]).write_text(s)
PY
