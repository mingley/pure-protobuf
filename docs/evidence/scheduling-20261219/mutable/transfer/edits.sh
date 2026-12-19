#!/usr/bin/env bash
# Build all three native inputs at the same absolute source path.
set -euo pipefail
data=$(cd "$(dirname "$0")" && pwd)
src=${1:?clean scratch checkout of 46b439dd}
peers=${2:?absolute output of the full five-way comparison}
out=${3:?new absolute directory}
cpu=${4:-3}
[[ $out == /* && ! -e $out && $peers == /* ]]
cd "$src"
test "$(git rev-parse HEAD)" = 46b439dd8e0ed517ad5eff0fcb55bb046371b013
git diff --quiet HEAD --
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
for arm in base drop-test current; do
    case $arm in
        drop-test) git apply "$data/../empty-header.patch" ;;
        current) git apply "$data/../move.patch" ;;
    esac
    export CARGO_TARGET_DIR="$out/build-$arm"
    python3 -B "$data/../replacements.py" build "$out" "$peers" third_party/protobuf "$arm"
done
git apply -R "$data/../move.patch" "$data/../empty-header.patch"
git diff --quiet HEAD --
taskset -c "$cpu" python3 -B "$data/../replacements.py" capture "$out"
python3 -B "$data/../report.py" "$out" --replacements
