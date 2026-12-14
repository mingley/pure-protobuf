#!/usr/bin/env bash
# Run in the build directory. Emit two parse + read + drop caller profiles.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/packed_window/g' \
    -e 's/fresh packed setter and first write, 16 words/read one int32 from field 6/' \
    -e 's/reused output, 4096 iterations and warm-up/1000 iterations/' \
    -e 's/12 callers/32 callers/' -e 's/height="360"/height="540"/' -e 's/358 - 22/538 - 22/' \
    "$here/../packed-conversion-20261212/flame.py" > flame.py
for name in rpc ids detached; do
    shape=$name
    operation=read
    if [[ $name == detached ]]; then
        shape=rpc
        operation=shareoverread
    fi
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=32 \
        --callgrind-out-file="$name.cg" ./field.time pbrs "$shape" "$operation" 1 1000 >/dev/null
    python3 -B flame.py "$name.cg"
done
