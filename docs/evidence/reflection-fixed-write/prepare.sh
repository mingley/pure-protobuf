#!/usr/bin/env bash
# Use the same fixture slots and frame inspection as the two prior size studies.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
bash "$study/../reflection-packed-preflight/study.sh" --prepare
sed -i 's/"current", "checked", "shape", "peer"/"current", "checked", "peer"/' timing.py
sed -e 's/== (0 if binary.startswith("shape") else 6)/== 6/' \
    -e 's/("current", "checked", "shape")/("current", "checked")/' \
    "$study/../reflection-fixed-tail/frames.py" > frames.py
