#!/usr/bin/env bash
# The default report is read-only. Fresh measurements require a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
previous="$study/../packed-varint-merge-20261212"
controls="$study/../packed-wide-reads-20261211"
segments="$study/../packed-segments-20261212"
base=dd865c8eba4cb93e01867890a501d3c84a802830
helper_base=1359426c4b0a4ce4a1493ae442e2df7b2bf052d9

if [[ $# == 0 ]]; then
    for sample in components repeat; do
        echo "=== $sample ==="
        python3 -B "$study/probe.py" "$study/$sample.csv.gz"
    done
    for trial in wide combined; do
        for layout in controls segments; do
            script="$controls/measure_reads.py"
            if [[ $layout == segments ]]; then script="$segments/segments.py"; fi
            folder="$study/$trial/$layout"
            echo "=== $trial $layout ==="
            python3 -B "$script" "$folder/paired.csv.gz"
            python3 -B "$script" "$folder/long.csv.gz" --long
        done
    done
    python3 -B "$study/score.py" "$study/wide" "$study/combined"
    exit 0
fi
if [[ $# != 2 || -e $2 || ! $1 =~ ^(probe|wide|combined)$ ]]; then
    echo "Usage: bash replay.sh [probe|wide|combined NEW_DIRECTORY]" >&2
    exit 2
fi

mkdir -- "$2"
cd -- "$2"
repo=$(git -C "$study" rev-parse --show-toplevel)
mkdir objects
GIT_ALTERNATE_OBJECT_DIRECTORIES=$(git -C "$repo" rev-parse --path-format=absolute --git-path objects)
export GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_OBJECT_DIRECTORY="$PWD/objects" GIT_INDEX_FILE="$PWD/index"
case $1 in
    probe) rev=$helper_base; patch="$previous/helper.patch" ;;
    wide) rev=$base; patch="$study/wide.patch" ;;
    combined) rev=0c9f4b374427de4850699126d0af64b75195b8d7; patch= ;;
esac
git -C "$repo" read-tree "$rev"
if [[ -n $patch ]]; then git -C "$repo" apply --cached --unidiff-zero "$patch"; fi
trial=$(git -C "$repo" write-tree)
echo "Test tree $trial"
repeat=()
if [[ -n ${REPEAT_CPU:-} ]]; then repeat=(taskset -c "$REPEAT_CPU"); fi

if [[ $1 == probe ]]; then
    bash "$study/build.sh" "$base" main
    bash "$study/build.sh" "$trial" helper
    python3 -B "$study/probe.py" components.csv.gz --capture helper
    "${repeat[@]}" python3 -B "$study/probe.py" repeat.csv.gz --capture helper
    exit 0
fi
bash "$previous/build.sh" "$base" base
bash "$previous/build.sh" "$trial" trial
(cd segments && bash "$study/profile.sh" base trial)
for layout in controls segments; do
    script="$controls/measure_reads.py"
    if [[ $layout == segments ]]; then script="$segments/segments.py"; fi
    (cd "$layout" && PYTHONPATH="$segments/../packed-construction-20261211:$controls" python3 -B - "$script" <<'PY'
import sys, runpy, measure
measure.MODES = {'alloc': 2, 'ir': 2, 'cpu': 16}
sys.argv = [sys.argv[1], 'paired.csv', '--capture', 'trial']
runpy.run_path(sys.argv[0], run_name='__main__')
PY
    )
done
(cd controls && "${repeat[@]}" python3 -B "$controls/measure_reads.py" long.csv --capture trial --long)
(cd segments && "${repeat[@]}" python3 -B "$segments/segments.py" long.csv --capture trial --long)
python3 -B "$study/score.py" "$PWD"
