#!/usr/bin/env bash
# Reuse PK-19d's ordered blocks, clocks, counters and histogram checks.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
parent=$(dirname "$here")
if (( $# == 0 )); then
    cd "$here"
elif (( $# == 1 )); then
    : "${REPEAT_CPU:?set REPEAT_CPU to a second allowed CPU}"
    mkdir -- "$1"
    cd -- "$1"
    export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
    bash "$parent/build.sh" copy
    bash "$parent/profile.sh" copy
    python3 -B "$parent/capture.py" --copy
else
    echo "Usage: bash replay.sh [new-scratch-directory]" >&2
    exit 2
fi
python3 -B "$parent/report.py" --copy
