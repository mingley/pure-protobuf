#!/usr/bin/env bash
# Run in stages/old after building. Keep setup outside packed_window.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/warm Rpc32/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="640"/' -e 's/358 - 22/638 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
for case in sharelatefullsize9 sharelatefullreuse9 sharelatefullnomapreuse9 sharewidereuse5; do
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=32 \
        --callgrind-out-file="$case.cg" ./field.time pbrs rpc "${case%?}" "${case: -1}" 1000 >/dev/null
    python3 -B flame.py "$case.cg"
done
