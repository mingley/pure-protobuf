#!/usr/bin/env bash
# Run inside old or new. The profile counts only parse, first read and drop.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/parse and read one ID/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="540"/' -e 's/358 - 22/538 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
    --compress-pos=no --compress-strings=no --separate-callers=32 \
    --callgrind-out-file=shareoverread1.cg ./field.time pbrs rpc shareoverread 1 1000 >/dev/null
python3 -B flame.py shareoverread1.cg
python3 -B "$here/study.py" collect --profile
