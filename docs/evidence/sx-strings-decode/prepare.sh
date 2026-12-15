#!/usr/bin/env bash
# Reuse the locked SX build, proof counter and timer from PK-33.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git rev-parse --show-toplevel)
out=${1:?pass an absolute scratch directory}
bash "$repo/docs/evidence/sx-small-decode/prepare.sh" "$out"
sed -i '/^\/\/ prepare.sh supplies/,$d' "$out/probe.rs"
sed -i 's/SX Small decode and drop/SX Strings decode and drop/; s/8 batches of 256/8 batches of 4/' "$out/flame.py"
cat "$here/probe.rs" >> "$out/probe.rs"
# Count returned bytes in the same allocator window, including replaced blocks.
# Only the allocation binary uses the modified counter.
python3 -B - "$out/build.sh" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
line = '    cat "$here/probe.rs"'
text = p.read_text()
if text.count(line) != 1:
    raise ValueError("proof build script changed")
extra = r'''    sed -i '
        /pub static BYTES:/a\    pub static FREED: AtomicU64 = AtomicU64::new(0);
        /BYTES.store(0,/a\        FREED.store(0, Ordering::SeqCst);
        /BYTES.fetch_add(new as/a\                FREED.fetch_add(old.size() as u64, Ordering::Relaxed);
        /unsafe fn dealloc(/a\            if ENABLED.load(Ordering::Relaxed) { FREED.fetch_add(layout.size() as u64, Ordering::Relaxed); }
    ' "$app/src/main.rs"'''
anchor = 'args=(--locked'
if text.count(anchor) != 1:
    raise ValueError("proof build flags changed")
p.write_text(text.replace(anchor, extra + "\n" + anchor))
PY

# Use only the pinned source and its two lockfiles. Keep the prototype
# outside the checkout and build the same generated consumer for each.
base=6b2507e4bfe7bcac409150637ca96e5a909685a9
mkdir "$out/original"
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src \
    bench/sx tests/proof/codec_benchmark/src/main.rs | tar -x -C "$out/original"
cp -R "$out/original" "$out/candidate"
(cd "$out/candidate" && git apply --unidiff-zero "$here/candidate.patch")
sed -i 's/^repo=$(git rev-parse --show-toplevel)$/repo=${PBRS_SRC:?}/' "$out/build.sh"
grep -Fqx 'repo=${PBRS_SRC:?}' "$out/build.sh"
