#!/usr/bin/env bash
# Run at the repository root with an unused output path.
set -euo pipefail
out=${1:?new absolute output directory}
upstream=${2:?absolute path to the pinned protobuf checkout}
dir=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
cp "$dir"/../{build.sh,driver.rs,heap.rs,ownership.rs,peer-owners.c,screen.py,verify.sh,report.py} "$work/"
cat "$dir"/../{mixed,bounded,prefilter}.patch > "$work/mixed.patch"
patch --batch --fuzz=0 -p1 -d "$work" < "$dir/events.patch"
exec 9>"${PBRS_BENCH_LOCK:-/tmp/pbrs-bench.lock}"
flock -s 9
bash "$work/build.sh" "$out" "$upstream" "${3:-}"
flock -u 9
flock 9
python3 -B "$dir/capture.py" "$out"
flock -u 9
