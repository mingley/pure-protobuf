#!/usr/bin/env bash
# Default to the saved data. To collect fresh samples give a new output path.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
first="$here/condition"
second="$here/guarded"
if [[ $# == 1 ]]; then
    : "${REPEAT_CPU:?choose an allowed CPU below the highest one}"
    python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit(f"REPEAT_CPU must be an available CPU other than {max(allowed)}")
PY
    mkdir -- "$1"
    cd -- "$1"
    export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}
    bash "$here/build.sh" base
    bash "$here/build.sh" condition
    python3 -B "$here/compare.py" --capture "$REPEAT_CPU"
    bash "$here/build.sh" guarded
    python3 -B "$here/compare.py" --capture "$REPEAT_CPU"
    first="$PWD/condition"
    second="$PWD"
elif [[ $# != 0 ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi

python3 -B "$here/compare.py" --results "$first"
python3 -B "$here/compare.py" --results "$second"
python3 -B - "$first" "$second" <<'PY'
import json
from pathlib import Path
import sys
first, second = map(Path, sys.argv[1:])
for suite in ("empty", "segments", "controls"):
    if not (second / suite / "paired.json").is_file():
        continue
    a, b = (json.loads((root / suite / "paired.json").read_text()) for root in (first, second))
    for binary in ("base.time", "base.alloc"):
        if a["sha256"][binary] != b["sha256"][binary]:
            raise ValueError(f"base changed for {suite}/{binary}")
print("Baseline executable hashes match across comparisons")
PY
