#!/usr/bin/env bash
# Without arguments, verify the archived run using only Python 3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    cd "$here"
    exec python3 -B check.py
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
prior="$here/../scalar-merge-20261213/profile.sh"
sed -e 's/typed merge of six implicit scalars/wire merge of a four-byte int64/' \
    -e 's/pbrs typed 6/pbrs width 4/' "$prior" > profile.sh
for version in base sliced trial; do
    if [[ $version == sliced && ${REPLAY_HELD:-0} != 1 ]]; then continue; fi
    build=${version/sliced/trial}
    bash "$here/build.sh" "$build" 8a8681824f7bc4dd8e7021816c5833776933ca3d "$version"
    bash -c 'source profile.sh' "$prior" "$build"
    python3 -B "$here/check.py" --capture "$build"
    if [[ $version == sliced ]]; then
        mkdir sliced
        mv trial.time trial.alloc trial.json trial.cg trial.svg sliced/
    fi
done
python3 -B "$here/check.py" --capture paired
taskset -c "$REPEAT_CPU" python3 -B "$here/check.py" --capture long
gzip -n -9 paired.csv long.csv
python3 -B "$here/check.py"
