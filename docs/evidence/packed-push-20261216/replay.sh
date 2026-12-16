#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
suite="$here/../packed-split-20261216"
export PYTHONPATH="$suite"
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B check.py
    python3 -B times.py
    (cd longer && python3 -B ../recheck.py)
    exit
fi
repo=$(git -C "$here" rev-parse --show-toplevel)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true
mkdir "$1"
cd "$1"
bash "$here/prepare.sh" "$repo"
for arm in base new; do
    if [[ "$arm" == new ]]; then
        (cd src && git apply "$here/fresh.patch")
    fi
    for mode in time alloc; do
        bash build.sh "$arm.$mode"
    done
    bash "$here/screen.sh" "$arm"
done
python3 -B "$here/check.py"
python3 -B "$here/times.py" --capture
mkdir longer
(
    cd longer
    ln -s ../base.time
    ln -s ../new.time
    python3 -B "$here/recheck.py" --capture
)
