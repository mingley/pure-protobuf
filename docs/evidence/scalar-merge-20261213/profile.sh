#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-conversion-20261212/flame.py"
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/typed merge of six implicit scalars/' \
    -e 's/reused output, 4096 iterations and warm-up/reused destination, 1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="540"/' -e 's/358 - 22/538 - 22/' \
    "$prior" > flame.py
valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
    --compress-pos=no --compress-strings=no --separate-callers=32 \
    --callgrind-out-file="$1.cg" "./$1.time" pbrs typed 6 1000
python3 -B flame.py "$1.cg"
python3 -B - "$1.cg" <<'PY'
from flame import frames_for
from pathlib import Path
import sys
profile = Path(sys.argv[1])
frames = frames_for(profile)
total = frames[("packed_window",)]
if f'totals: {total}\n' not in profile.read_text():
    raise ValueError("incomplete flamegraph")
for stack, count in frames.most_common(12):
    print(f"{100 * count / total:5.1f}%", stack[-1])
PY
