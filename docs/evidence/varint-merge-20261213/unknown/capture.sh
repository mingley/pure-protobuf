#!/usr/bin/env bash
# Run in build.sh's scratch directory after both builds and snapshots.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
: "${REPEAT_CPU:?choose a second allowed CPU}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit("choose an allowed CPU other than the highest")
PY
for link in normal shuffled; do
    test ! -e "$link/known" && test ! -e "$link/controls" || exit 2
    for rev in base trial; do
        test -s "$link/$rev.json"
        test -x "$link/$rev.time"
    done
done
for link in normal shuffled; do
    (
        cd "$link"
        python3 -B "$here/probe.py" --capture paired
        taskset -c "$REPEAT_CPU" python3 -B "$here/probe.py" --capture long
        gzip -n -9 {known,controls}/{paired,long}.csv
    )
done
