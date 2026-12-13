#!/usr/bin/env bash
# Replay the committed samples by default. Supply a new path to make a fresh capture.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
prior="$here/../packed-nine-20261213"
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B "$here/compare.py"
    (cd limit && python3 -B "$here/compare.py" --screen)
    exit
fi
if [[ $# != 1 ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
: "${REPEAT_CPU:?choose another allowed CPU for the repeat}"
python3 -B - "$REPEAT_CPU" <<'PY'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit(f"REPEAT_CPU must be an available CPU other than {max(allowed)}")
PY
mkdir -- "$1"
cd -- "$1"
for revision in base trial; do
    bash "$here/build.sh" "$revision"
    (cd controls && bash "$prior/profile.sh" "$revision")
done
python3 -B "$prior/trace.py" --separate > separate.json
python3 -B "$here/cost.py" > cost.json
python3 -B "$here/compare.py" --capture

# Keep the original base. Restrict the follow-up to the six width checks.
bash "$here/build.sh" bounded
for suite in controls switch; do
    mkdir -p "limit/$suite"
    for mode in time alloc; do
        cp "$suite/base.$mode" "limit/$suite/"
        cp "$suite/bounded.$mode" "limit/$suite/trial.$mode"
    done
done
cd limit
(cd controls && bash "$prior/profile.sh" trial)
python3 -B "$prior/trace.py" --separate > separate.json
python3 -B "$here/cost.py" > cost.json
python3 -B "$here/compare.py" --capture --screen
