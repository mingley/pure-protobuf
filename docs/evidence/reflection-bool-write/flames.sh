#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
for op in fresh reuse; do
    sed -e 's/pbrs_codec_proof::main/reflection_screen::batch/g' \
        -e 's/fresh packed setter and first write, 16 words/256 packed booleans/' \
        -e "s/reused output, 4096 iterations and warm-up/$op, 256 writes/" \
        "$study/../packed-conversion-20261212/flame.py" > flame.py
    for label in "$@"; do
        part=$(python3 -B -c 'import json, sys; print(2 * (1 + list(json.load(open(sys.argv[1]))).index(sys.argv[2])))' "$label.json" "bool/$op")
        python3 -B flame.py "$label.cg.$part"
        mv "$label.cg.svg" "$label-$op.svg"
    done
done
