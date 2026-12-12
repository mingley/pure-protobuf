#!/usr/bin/env bash
# Run from controls/ after building the generated client.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/read 256 int64 IDs, five to nine bytes each/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' \
    -e 's/height="360"/height="540"/' -e 's/358 - 22/538 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
for name in "$@"; do
    for n in 500 1000; do
        valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
            --compress-pos=no --compress-strings=no --separate-callers=32 \
            --callgrind-out-file="$name-$n.cg" "./$name.time" pbrs readlarge 256 "$n" >/dev/null
    done
    python3 -B flame.py "$name-1000.cg"
done
# Inclusive instruction counts per operation. Subtract fixed harness costs.
python3 -B - "$@" <<'PY'
import json
import sys
from pathlib import Path
from flame import frames_for


def regions(file):
    stacks = frames_for(file)
    total = stacks[('packed_window',)]
    if f'totals: {total}\n' not in file.read_text():
        raise ValueError(f'truncated caller paths in {file}')

    def inclusive(name):
        return sum(v for k, v in stacks.items() if k[-1].startswith('pbrs::wire::' + name))

    return dict(total=total, validation=inclusive('validate_bulk_16'),
                bulk=inclusive('bulk_decode_varints'), wide=inclusive('decode_wide_'))


for name in sys.argv[1:]:
    low, high = (regions(Path(f'{name}-{n}.cg')) for n in (500, 1000))
    counts = {key: (high[key] - low[key]) / 500 for key in high}
    Path(f'{name}-profile.json').write_text(json.dumps(counts, indent=2) + '\n')
PY
