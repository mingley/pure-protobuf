#!/usr/bin/env bash
# Without an argument, replay the saved captures with Python 3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
controls="$here/../varint-writes-20261212"
if (( $# == 0 )); then
    cd "$here"
    cmp base.json ordered/base.json
    echo "Narrow before choosing the length"
    python3 -B check.py
    echo "Keep the original width checks"
    (cd ordered && python3 -B ../check.py)
    python3 -B - "$controls" <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, sys.argv[1])
import writes
writes.costs("samples", Path.cwd(), False)
PY
    exit
fi
if (( $# != 1 )); then exit 2; fi
: "${REPEAT_CPU:?choose another CPU for the longer run}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
cpus = os.sched_getaffinity(0)
if int(sys.argv[1]) not in cpus - {max(cpus)}:
    sys.exit("choose a CPU other than the highest allowed one")
PY
mkdir -- "$1"
cd -- "$1"
bash "$here/trials.sh" "$PWD/code"
base=f12856d45376b6e1ac79e25a8bb8e6f2b8a1d00e
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
mkdir narrow ordered controls
bash "$here/build.sh" base
bash "$here/profile.sh" base
python3 -B "$here/check.py" --capture base
for version in narrow ordered; do
    bash "$here/build.sh" trial "$(cat "code/$version.tree")" "$PWD/code"
    bash "$here/profile.sh" trial
    python3 -B "$here/check.py" --capture trial
    bash "$here/capture.sh"
    python3 -B "$here/check.py"
    cp base.json "$version/"
    mv trial.* {paired,long,link}.{csv.gz,json} {paired,long,link}-tails.json.gz "$version/"
done
cd controls
bash "$controls/build.sh" "$PWD/../code" base "$base"
python3 -B "$controls/writes.py" before --run
bash "$controls/build.sh" "$PWD/../code" candidate "$(cat ../code/narrow.tree)"
python3 -B "$controls/writes.py" samples --run
