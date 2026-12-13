#!/usr/bin/env bash
# The default replays archived observations without a build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213"
if [[ $# == 0 ]]; then
    cd "$here"
    ext=csv.gz
elif [[ $# == 1 ]]; then
    : "${REPEAT_CPU:?choose a second available CPU for the longer run}"
    python3 -B - "$REPEAT_CPU" <<'CHECK'
import os
import sys
allowed = os.sched_getaffinity(0)
if int(sys.argv[1]) not in allowed - {max(allowed)}:
    sys.exit(f"REPEAT_CPU must be an available CPU other than {max(allowed)}")
CHECK
    mkdir -- "$1"
    cd -- "$1"
    bash "$here/build.sh" base
    (cd controls && bash "$here/profile.sh" base)
    ext=csv
else
    echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2
    exit 2
fi
for option in inline loop after joint; do
    dest=$option
    if [[ $option == joint ]]; then dest=.; fi
    echo "=== $option ==="
    if [[ $ext == csv ]]; then
        bash "$here/build.sh" "$option"
        (
            cd "$dest"
            python3 -B "$prior/linked.py" --capture
            python3 -B "$here/trace.py" > trace.json
        )
    else
        python3 -B "$prior/linked.py" "$dest/linked.json"
    fi
done
if [[ $ext == csv ]]; then
    bash "$here/build.sh" trial
    bash "$here/latency.sh" trial base
    (cd controls && bash "$here/profile.sh" trial)
    python3 -B "$here/trace.py" --separate > separate.json
    (cd controls && python3 -B "$here/tails.py" paired-tails.json.gz --capture)
    (cd controls && taskset -c "$REPEAT_CPU" python3 -B "$here/tails.py" long-tails.json.gz --capture)
else
    for run in paired long; do
        python3 -B "$here/tails.py" "controls/$run-tails.json.gz"
    done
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
python3 -B "$here/summary.py"
