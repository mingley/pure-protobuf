#!/usr/bin/env bash
# Run after build.sh in the same scratch directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
: "${REPEAT_CPU:?select a second allowed logical CPU below the highest allowed one}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys

cpus = os.sched_getaffinity(0)
if int(sys.argv[1]) not in cpus - {max(cpus)}:
    raise ValueError("repeat on a different allowed CPU")
PY
python3 -B "$here/check.py" --verify
for link in normal shuffled; do (
    cd "$link"
    python3 -B "$here/check.py" --capture short
    taskset -c "$REPEAT_CPU" python3 -B "$here/check.py" --capture long
    gzip -9n short.csv long.csv
); done
for link in normal shuffled; do (
    cd "$link"
    python3 -B "$here/check.py" --trace
); done
