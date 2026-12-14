#!/usr/bin/env bash
# Run in base/old after building. Keep setup outside packed_window.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/warm map output/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="640"/' -e 's/358 - 22/638 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
for case in sharereuse0 sharereuse1 sharereuse16 sharelongreuse16 sharehighreuse4; do
    mode=$(echo "$case" | tr -d 0-9)
    count=$(echo "$case" | tr -d a-z)
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=32 \
        --callgrind-out-file="$case.cg" ./field.time pbrs rpc "$mode" "$count" 1000 >/dev/null
    python3 -B flame.py "$case.cg"
done
