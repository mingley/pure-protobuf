#!/usr/bin/env bash
# Run from the isolated build directory prepared by build.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
(
    cd "$1"
    python3 -B "$here/warm.py" collect --profile
    # Use the same flame graph renderer as the previous panel.
    sed -e 's/pbrs_codec_proof::main/packed_window/g' \
        -e 's/fresh packed setter and first write, 16 words/packed int32/' \
        -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
        -e 's/12 callers/32 callers/' -e 's/height="360"/height="640"/' -e 's/358 - 22/638 - 22/' \
        "$here/../packed-conversion-20261212/flame.py" > flame.py
    for case in shareshortagain9 sharewideagain5 sharelateagain9 shareshortfirst9 lateagain9; do
        valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
            --compress-pos=no --compress-strings=no --separate-callers=32 \
            --callgrind-out-file="$case.cg" ./field.time pbrs rpc "${case%?}" "${case: -1}" 1000 >/dev/null
        python3 -B flame.py "$case.cg"
    done
)
(cd "original/$1" && python3 -B "$here/warm.py" original collect --profile)
for group in private controls; do
    (
        mkdir -p "$group/$1"
        cd "$group/$1"
        for exe in field.time field.alloc; do ln -s "../../$1/$exe" "$exe"; done
        python3 -B "$here/warm.py" "$group" collect --profile
    )
done
