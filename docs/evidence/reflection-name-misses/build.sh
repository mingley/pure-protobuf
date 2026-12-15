#!/usr/bin/env bash
# Rebuild the application and comparison from pinned pbrs source.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
before=c4f80cc23d9b12bcce4544ee972e0626a6f03dcd
after=6adfc05243f5911064ed3a1c2c855cdfe53c4dfc
export RUSTUP_TOOLCHAIN=1.100.0
mkdir -- "${1:?pass a new scratch directory}"
bash "$here/../reflection-short-read/build.sh" "$1" "$before"
cd "$1"
bash "$here/consumer.sh" before "$before"
python3 -B "$here/capture.py" before
bash "$here/consumer.sh" after "$after"
python3 -B "$here/capture.py" after
python3 -B "$here/capture.py" time
python3 -B "$here/results.py" --folder "$PWD"
