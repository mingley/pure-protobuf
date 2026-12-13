#!/usr/bin/env bash
# With no arguments, check the saved results without building or timing anything.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    exec python3 -B "$here/report.py"
elif [[ $# != 1 ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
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
for revision in base trial; do
    bash "$here/build.sh" "$revision"
    bash "$here/profile.sh" "$revision"
done
python3 -B "$here/sweep.py" --capture
python3 -B "$here/report.py" --capture "$REPEAT_CPU"
