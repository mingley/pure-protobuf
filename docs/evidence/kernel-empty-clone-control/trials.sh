#!/usr/bin/env bash
# Run from the repository root with a new absolute output path.
set -euo pipefail
out=${1:?specify a fresh absolute path}
[[ "$out" = /* && ! -e "$out" ]]
mkdir "$out"
here=$(cd "$(dirname "$0")" && pwd)
base=a332b64237f135a716f9e9af3102ce1a24ef0b25
driver=docs/evidence/kernel-byte-payloads
for trial in count fold; do
    patchfile="$here/$trial/trial.patch"
    # Use the standard probe. Change only the Rust source for the trial.
    git show "$base:$driver/build.sh" |
        sed -e "s/^before=.*/before=$base/" -e "s|^here=.*|here=$driver|" \
            -e '/^        git archive "\$after"/c\        patch -d "$out/arm" -p1 --batch --fuzz=0 < "$patchfile"' \
            -e 's|{layout,decode}|{arena,layout,decode}|' \
            -e '/^    for suite in bytes numeric/s/bytes numeric/bytes/' \
            -e '/^[(]cd /d' | patchfile="$patchfile" bash -s -- "$out/$trial" clone
    (cd "$out/$trial" && sha256sum peer bytes/desc bytes/{base,fast}/time > pins.sha256)
    cpu=1
    if [[ "$trial" = fold ]]; then cpu=2; fi
    taskset -c "$cpu" python3 -B - "$here" "$out/$trial/bytes" <<'PYTHON' > "$out/$trial/timing.jsonl"
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
from cross import SIZES, timing
timing.SIZES = dict(list(SIZES.items())[:4])
timing.measure(Path(sys.argv[2]))
PYTHON
done
