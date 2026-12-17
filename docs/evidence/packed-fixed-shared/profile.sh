#!/usr/bin/env bash
set -euo pipefail
out=${1:?absolute path containing base and fast builds}
mkdir "$out/profiles"
for role in base fast; do
    for n in 8 16; do
        valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
            --separate-callers=16 --callgrind-out-file="$out/profiles/$role-$n.cg" \
            "$out/$role/merge.cpu" pbrs-shared fixed read 16384 1 "$n" > /dev/null
    done
done
sed -e 's/codec_pbrs::record_window/merge::main::{closure#0}/g' \
    -e 's/first read of all counts in a parsed SX Large/parse and sum 64 KiB of shared fixed32/' \
    -e 's/8 fresh messages/1 preflight and 16 reads/' \
    -e 's/up to 32 callers/up to 16 callers/' \
    docs/evidence/sx-record-counts/flame.py > "$out/profiles/chart.py"
for role in base fast; do
    python3 -B "$out/profiles/chart.py" "$out/profiles/$role-16.cg"
done
python3 -B - "$out/profiles" <<'PY'
import json
from pathlib import Path
from runpy import run_path
import sys
folder = Path(sys.argv[1])
frames = run_path(str(folder / "chart.py"))["frames_for"]
totals = {}
for role in ("base", "fast"):
    counts = {}
    for n in (8, 16):
        counts[n] = frames(folder / f"{role}-{n}.cg")["merge::main::{closure#0}",]
    if not counts[16] > counts[8] > 0:
        raise ValueError(counts)
    totals[role] = dict(reads_8=counts[8], reads_16=counts[16], per_read=(counts[16]-counts[8])/8)
print(json.dumps(totals, indent=2))
PY
