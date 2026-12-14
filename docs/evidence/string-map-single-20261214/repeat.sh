#!/usr/bin/env bash
# Pass four distinct allowed CPU numbers. All products stay in a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
python3 - "$@" <<'PY'
import os
import sys
cpus = list(map(int, sys.argv[1:]))
if len(cpus) != 4 or len(set(cpus)) != 4 or not set(cpus) <= os.sched_getaffinity(0):
    sys.exit("supply four distinct available CPU numbers")
PY
work=$(mktemp -d)
echo "Writing raw results to $work"
cd "$work"
bash "$study/prepare.sh"
for label in base single unified; do
    if [[ $label != base ]]; then
        (cd src && git apply "$study/$label.patch")
        bash build.sh "$label"
    fi
    bash profile.sh "$label"
    (cd "$label/old" && bash "$study/../string-map-output-20261214/stacks.sh")
done
python3 -B "$study/maps.py" --results .
for phase in initial swap; do
    flags=()
    for link in old new; do
        short=$1
        long=$2
        if [[ $link == new ]]; then short=$3; long=$4; fi
        out="$work/unified/$link"
        if [[ $phase == swap ]]; then
            flags=(--swap)
            out="$out/swap"
            mkdir "$out"
            tmp=$short
            short=$long
            long=$tmp
        fi
        mkdir "$link-$phase"
        (
            cd "$link-$phase"
            ln -s "../base/$link" old
            ln -s "../unified/$link/field.time" "../unified/$link/field.alloc" .
            python3 -B "$study/timing.py" "${flags[@]}" --cpus "$short" "$long"
            cp paired.json.gz long.json.gz "$out/"
        )
    done
    python3 -B "$study/timing.py" "${flags[@]}" --results .
done
python3 -B "$study/batch.py" --collect "$1" "$3"
python3 -B "$study/batch.py" --results .
