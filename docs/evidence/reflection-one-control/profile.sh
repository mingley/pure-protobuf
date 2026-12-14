#!/usr/bin/env bash
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
sed -e 's/pbrs_codec_proof::main/reflection_screen::batch/g' \
    -e 's/fresh packed setter and first write, 16 words/one packed int32/' \
    -e 's/reused output, 4096 iterations and warm-up/reused output, 256 calls/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
python3 -B "$study/profile.py"
gzip -n -9 -f profiles.json
