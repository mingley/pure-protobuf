#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
for case in double words; do
    sed -e 's/pbrs_codec_proof::main/reflection_screen::batch/g' \
        -e "s/fresh packed setter and first write, 16 words/$case repeated values/" \
        -e 's/reused output, 4096 iterations and warm-up/reused vector, 256 writes/' \
        "$study/../packed-conversion-20261212/flame.py" > flame.py
    for label in "$@"; do
        part=$(python3 -B -c 'import json, sys; print(2 * (1 + list(json.load(open(sys.argv[1]))).index(sys.argv[2])))' "$label.json" "$case/reuse")
        python3 -B flame.py "$label.cg.$part"
        mv "$label.cg.svg" "$label-$case.svg"
    done
done
