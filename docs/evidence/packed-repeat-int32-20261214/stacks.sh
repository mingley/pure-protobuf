#!/usr/bin/env bash
# Both policies run from the same caller. Profile a thousand second writes.
set -euo pipefail
test -s old/flame.py
cd reuse/old
for operation in shareshortagain shareshortreuse shareshortreserve; do
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=32 \
        --callgrind-out-file="$operation.cg" ./field.time pbrs rpc "$operation" 9 1000 >/dev/null
    python3 -B ../../old/flame.py "$operation.cg"
done
