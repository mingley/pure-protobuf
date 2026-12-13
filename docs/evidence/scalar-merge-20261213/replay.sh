#!/usr/bin/env bash
# With no arguments this only checks and prints the saved evidence.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B report.py
    exec python3 -B controls.py
fi
if [[ $# != 1 ]]; then exit 2; fi
: "${REPEAT_CPU:?select an allowed CPU other than the highest one}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
available = os.sched_getaffinity(0)
if int(sys.argv[1]) not in available - {max(available)}:
    sys.exit("choose another CPU for the longer run")
PY
mkdir -- "$1"
cd -- "$1"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
for build in base trial; do
    bash "$here/build.sh" "$build" 2baf2faf30dfccd4c2a8a6a1c7b72c14cf87f1ca
    bash "$here/profile.sh" "$build"
    python3 -B "$here/report.py" --capture "$build"
done
python3 -B "$here/report.py" --capture paired
taskset -c "$REPEAT_CPU" python3 -B "$here/report.py" --capture long
gzip -n -9 paired.csv long.csv
python3 -B "$here/report.py"
bash "$here/controls.sh"
bash "$here/same-path.sh"
cd controls
python3 -B "$here/controls.py" --capture "$REPEAT_CPU"
