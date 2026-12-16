#!/usr/bin/env bash
# Reuse the PK-14o generated consumer, controls, and reporting checks.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
suite="$here/../packed-split-20261216"
if [[ $# == 0 ]]; then
    cd "$here"
    python3 -B "$suite/compare.py"
    PYTHONPATH="$suite" python3 -B "$here/long.py"
    (cd empty && PYTHONPATH="$suite" python3 -B "$here/long.py" --empty)
    (cd move && PYTHONPATH="$suite" python3 -B "$here/move/recheck.py")
    exit
fi
repo=$(git -C "$here" rev-parse --show-toplevel)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true
rev=5114f45e34e3da019bd1f9854f70205154fe3b8c
mkdir "$1"
cd "$1"
for file in prep.sh witness.sh; do
    sed "s/^rev=.*/rev=$rev/" "$suite/$file" > "$file"
done
bash prep.sh "$repo"
for arm in base new; do
    if [[ "$arm" == new ]]; then
        (cd src && git apply "$here/in-place.patch")
    fi
    for mode in time alloc; do
        bash "$suite/build.sh" "$arm.$mode"
    done
    bash "$suite/fixed.sh" "$repo" "$arm"
    python3 -B "$suite/fixed_cost.py" "$arm"
    bash "$suite/profile.sh" "$arm"
done
bash witness.sh "$repo"
if rustup target list --installed | grep -qx thumbv7em-none-eabi; then
    bash "$suite/alloc.sh"
fi
PYTHONPATH="$suite" python3 -B "$here/long.py" --capture
python3 -B "$suite/compare.py" --capture --fixed-first
mkdir empty
(
    cd empty
    ln -s ../base.time
    ln -s ../new.time
    PYTHONPATH="$suite" python3 -B "$here/long.py" --empty --capture
)
mkdir move
(
    cd move
    ln -s ../base.fixed
    ln -s ../new.fixed
    PYTHONPATH="$suite" python3 -B "$here/move/recheck.py" --capture
)
