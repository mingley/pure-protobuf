#!/usr/bin/env bash
# Without an argument, replay the archived data with Python only.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if (( $# == 0 )); then
    cd "$here"
elif (( $# == 1 )); then
    : "${REPEAT_CPU:?set REPEAT_CPU to a second allowed CPU}"
    mkdir -- "$1"
    cd -- "$1"
    export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
    bash "$here/build.sh"
    bash "$here/profile.sh"
    python3 -B "$here/capture.py"
else
    echo "Usage: bash replay.sh [new-scratch-directory]" >&2
    exit 2
fi
python3 -B "$here/report.py"
