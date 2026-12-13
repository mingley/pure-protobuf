#!/usr/bin/env bash
# No argument rechecks the archived data. A new path requests a fresh local run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
python3 -B "$here/widths.py"
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B "$here/linked.py" linked.json
    ext=csv.gz
elif [[ $# == 1 ]]; then
    : "${REPEAT_CPU:?choose a second available CPU for the longer run}"
    mkdir -- "$1"
    cd -- "$1"
    bash "$here/build.sh"
    python3 -B "$here/linked.py" --capture
    (cd groups && bash "$here/profile.sh" base trial)
    python3 -B "$here/placement.py" > placement.json
    ext=csv
else
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
for suite in groups controls segments; do
    case "$suite" in
        groups) script="$here/../packed-runs-20261213/screen.py"; capture=(--capture); repeat=(--repeat) ;;
        controls) script="$here/../packed-wide-reads-20261211/measure_reads.py"; capture=(--capture trial); repeat=(--long) ;;
        segments) script="$here/../packed-segments-20261212/segments.py"; capture=(--capture trial); repeat=(--long) ;;
    esac
    echo "=== $suite ==="
    (
        cd "$suite"
        bind=()
        if [[ $ext == csv.gz ]]; then capture=(); else bind=(taskset -c "$REPEAT_CPU"); fi
        python3 -B "$script" "paired.$ext" "${capture[@]}"
        "${bind[@]}" python3 -B "$script" "long.$ext" "${capture[@]}" "${repeat[@]}"
    )
done
python3 -B "$here/../packed-validate-20261212/score.py" .

if [[ $ext == csv ]]; then
    python3 -B "$here/extra.py" --capture
else
    python3 -B "$here/extra.py"
fi
