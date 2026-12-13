#!/usr/bin/env bash
# Attribute the second packed-length pass in separate diagnostic binaries.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
test -e samples.json.gz
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_TARGET_DIR="$PWD/target-1"
old=3464bb2b7a797b526e9598e5a769aca51a2ef556
grouped=5a5ccbecf0d93ff9681fe27def02e65bdf547c62
for label in old grouped; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
        tar -x -C probe/pbrs-0.2.4
    cmp "$label.rs" probe/pbrs-0.2.4/src/dynamic.rs
    python3 -B - "$label" <<'PY'
from pathlib import Path
import sys
text = Path(sys.argv[1] + ".rs").read_text()
marker = "#[inline(always)]\nfn packed_payload"
assert text.count(marker) == 1
Path("probe/pbrs-0.2.4/src/dynamic.rs").write_text(text.replace(marker, marker.replace("always", "never")))
PY
    cargo build --locked --release --manifest-path probe/Cargo.toml
    cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label-out.1"
    valgrind --tool=callgrind --quiet --read-inline-info=yes --compress-pos=no --compress-strings=no \
        --separate-callers=12 --dump-before=reflection_screen::batch --dump-after=reflection_screen::batch \
        "--callgrind-out-file=$label-out.cg" "./$label-out.1" native cost > "$label-out.txt"
done
python3 -B "$study/stages.py"
