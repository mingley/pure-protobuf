#!/usr/bin/env bash
# Default to replay. Run --capture in the directory populated by build.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if (( $# == 0 )); then
    cd "$here"
elif [[ $# == 1 && $1 == --capture ]]; then
    : "${REPEAT_CPU:?choose an allowed CPU other than the highest one}"
    python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
cpus = os.sched_getaffinity(0)
if int(sys.argv[1]) not in cpus - {max(cpus)}:
    sys.exit("choose a second allowed CPU")
PY
    for link in normal shuffled; do
        for binary in "$link"/{base,trial}.{alloc,time}; do test -x "$binary"; done
        for name in short long; do
            for ext in .csv .csv.gz .json -tails.json.gz; do test ! -e "$link/$name$ext"; done
        done
    done
    for link in normal shuffled; do
        (
            cd "$link"
            python3 -B "$here/report.py" --capture short
            taskset -c "$REPEAT_CPU" python3 -B "$here/report.py" --capture long
            gzip -n -9 short.csv long.csv
        )
    done
else
    echo "Usage: bash replay.sh [--capture]" >&2
    exit 2
fi
python3 -B "$here/report.py"
