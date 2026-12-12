#!/usr/bin/env bash
set -euo pipefail
prior="$1"
label="$2"
sed -e 's/pbrs_codec_proof::main/merge::main/g' \
    -e 's/fresh packed setter and first write, 16 words/parse 16 int64 values in 8 runs/' \
    -e 's/4096 iterations/16 iterations/' \
    -e 's/reused output, /fresh parse, /' \
    "$prior/flame.py" >focus.py
valgrind --tool=callgrind --quiet --compress-pos=no --compress-strings=no --separate-callers=12 \
    --callgrind-out-file="$label-int64.cg" "./$label.cpu" pbrs int64 parse 16 8 16 >/dev/null
python3 -B focus.py "$label-int64.cg"
