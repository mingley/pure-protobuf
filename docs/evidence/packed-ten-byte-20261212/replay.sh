#!/usr/bin/env bash
# With no arguments, check and report the archived measurements.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
controls="$here/../packed-wide-reads-20261211"
segments="$here/../packed-segments-20261212"
builder="$here/../packed-varint-merge-20261212/build.sh"
score="$here/../packed-validate-20261212/score.py"
base=8ce3014368cef48d0a297627ab58aed276be4d7d

if [[ $# == 0 ]]; then
    for version in ten both low outline; do
        for layout in controls segments; do
            script="$controls/measure_reads.py"
            if [[ $layout == segments ]]; then script="$segments/segments.py"; fi
            folder="$here/$version/$layout"
            echo "=== $version $layout ==="
            python3 -B "$script" "$folder/paired.csv.gz"
            python3 -B "$script" "$folder/long.csv.gz" --long
        done
        python3 -B "$score" "$here/$version"
    done
    exit
fi
if [[ $# != 2 || -e $2 || ! $1 =~ ^(ten|both|low|outline)$ ]]; then
    echo "Usage: bash replay.sh [ten|both|low|outline NEW_DIRECTORY]" >&2
    exit 2
fi
mkdir -- "$2"
cd -- "$2"
repo=$(git -C "$here" rev-parse --show-toplevel)
mkdir objects
GIT_ALTERNATE_OBJECT_DIRECTORIES=$(git -C "$repo" rev-parse --path-format=absolute --git-path objects)
export GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_OBJECT_DIRECTORY="$PWD/objects" GIT_INDEX_FILE="$PWD/index"
git -C "$repo" read-tree "$base"
git -C "$repo" apply --cached --unidiff-zero "$here/$1/change.patch"
trial=$(git -C "$repo" write-tree)
echo "Test tree $trial"
repeat=()
if [[ -n ${REPEAT_CPU:-} ]]; then repeat=(taskset -c "$REPEAT_CPU"); fi
bash "$builder" "$base" base
bash "$builder" "$trial" trial
(cd controls && bash "$here/profile.sh" base trial)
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
python3 -B "$score" "$PWD"
