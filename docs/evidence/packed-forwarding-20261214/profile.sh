#!/usr/bin/env bash
# Run in phases/old and phases/new. Count only packed_window.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
python3 -B "$here/forward.py" collect --profile
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/shared Rpc32, 16 IDs/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="640"/' -e 's/358 - 22/638 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
for mode in sharefullforward sharefullfirst; do
    file="${mode}16.cg"
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=32 \
        --callgrind-out-file="$file" ./field.time pbrs rpc "$mode" 16 1000 >/dev/null
    python3 -B flame.py "$file"
done
