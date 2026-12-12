#!/usr/bin/env bash
# With no arguments, report the saved runs. Opt into measuring only in a fresh directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
wide="$study/../packed-wide-reads-20261211"
seg="$study/../packed-segments-20261212"
merge="$study/../packed-wire-merge-20261212"
base=1359426c4b0a4ce4a1493ae442e2df7b2bf052d9

report() {
    local folder=$1 name script suffix
    for name in controls segments; do
        script="$wide/measure_reads.py"
        if [[ $name == segments ]]; then script="$seg/segments.py"; fi
        suffix=csv
        if [[ -f $folder/$name/paired.csv.gz ]]; then suffix=csv.gz; fi
        python3 -B "$script" "$folder/$name/paired.$suffix"
        python3 -B "$script" "$folder/$name/long.$suffix" --long
    done
    PYTHONPATH="$merge" python3 -B - "$folder/merge" <<'PY'
import sys
from pathlib import Path
from report import report
report(Path(sys.argv[1]), 'samples')
PY
}

if [[ $# == 0 ]]; then
    for label in helper generic; do
        echo "=== $label ==="
        report "$study/$label"
    done
    for label in inline copyfirst outlined; do
        echo "=== $label screen ==="
        python3 -B "$study/screen.py" "$study/$label.json"
    done
    exit 0
fi
if [[ $# != 2 || -e $2 ]]; then
    echo "Usage: bash replay.sh [helper|generic|inline|copyfirst|outlined NEW_DIR]" >&2
    exit 2
fi
case $1 in
    helper|generic|inline) patches=("$1") ;;
    copyfirst|outlined) patches=(helper "$1") ;;
    *) exit 2 ;;
esac

mkdir -- "$2"
cd -- "$2"
out=$PWD
repo=$(git -C "$study" rev-parse --show-toplevel)
# Keep the index and new objects out of the source checkout. Restore the
# measured trees without depending on any unpublished development commits.
mkdir objects
GIT_ALTERNATE_OBJECT_DIRECTORIES=$(git -C "$repo" rev-parse --path-format=absolute --git-path objects)
export GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_OBJECT_DIRECTORY="$out/objects" GIT_INDEX_FILE="$out/index"
git -C "$repo" read-tree "$base"
for patch in "${patches[@]}"; do
    git -C "$repo" apply --cached --unidiff-zero "$study/$patch.patch"
done
trial=$(git -C "$repo" write-tree)
echo "Test tree $trial"

for name in base trial; do
    rev=$base
    if [[ $name == trial ]]; then rev=$trial; fi
    bash "$study/build.sh" "$rev" "$name"
    if [[ $1 != helper && $1 != generic ]]; then continue; fi
    # Keep the same TestAllTypesProto3 executable as PK-14n.
    mkdir -p tat
    (cd tat && bash "$study/../packed-fixed-view-20261212/build.sh" "$rev" "$name")
done
if [[ $1 != helper && $1 != generic ]]; then
    python3 -B "$study/screen.py" --capture
    python3 -B "$study/screen.py" screen.json
    exit 0
fi
mv tat/merge .
for name in base trial; do
    (cd merge && python3 -B "$merge/operations.py" "$name" &&
        bash "$study/focus.sh" "$study/../packed-conversion-20261212" "$name")
done
for name in controls segments; do
    script="$wide/measure_reads.py"
    if [[ $name == segments ]]; then script="$seg/segments.py"; fi
    # Same cases, peers, seed, blocks and counters as the earlier split and single-run studies.
    (cd "$name" && PYTHONPATH="$wide/../packed-construction-20261211:$wide" python3 -B - "$script" <<'PY'
import runpy
import sys
import measure
measure.MODES = {'alloc': 2, 'ir': 2, 'cpu': 16}
sys.argv = [sys.argv[1], 'paired.csv', '--capture', 'trial']
runpy.run_path(sys.argv[0], run_name='__main__')
PY
    )
done
(cd merge && python3 -B "$merge/report.py" --capture samples)
repeat=()
if [[ -n ${REPEAT_CPU:-} ]]; then repeat=(taskset -c "$REPEAT_CPU"); fi
(cd controls && "${repeat[@]}" python3 -B "$wide/measure_reads.py" long.csv --capture trial --long)
(cd segments && "${repeat[@]}" python3 -B "$seg/segments.py" long.csv --capture trial --long)
report "$out"
