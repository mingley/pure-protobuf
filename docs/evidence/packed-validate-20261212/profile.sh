#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/segments::main/g' \
    -e 's/fresh packed setter and first write, 16 words/parse a single packed run, 256 mixed IDs/' \
    -e 's/reused output, //' "$study/../packed-conversion-20261212/flame.py" > flame.py
for name in "$@"; do
    valgrind --tool=callgrind --quiet --compress-pos=no --compress-strings=no --separate-callers=12 \
        --callgrind-out-file="$name.cg" "./$name.time" pbrs parsesingle 256 4096 >/dev/null
    python3 -B flame.py "$name.cg"
done
