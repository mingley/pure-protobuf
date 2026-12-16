#!/usr/bin/env bash
# Read both trials, or reproduce one in a new directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]];then
    for trial in "$here/initial" "$here"; do
        cd "$trial"
        echo "Reading $trial"
        python3 -B "$here/compare.py"
        python3 -B "$here/controls.py"
    done
    exit
fi
trial=$here
case "$1" in
    split) trial="$here/initial" ;;
    refill) ;;
    *) echo 'Expected split or refill followed by a new path' >&2; exit 1 ;;
esac
repo=$(git -C "$here" rev-parse --show-toplevel)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true
mkdir "$2"
cd "$2"
bash "$here/prep.sh" "$repo"
for arm in base new;do
    if [[ "$arm" == new ]];then
        (cd src && git apply "$trial/split.patch")
    fi
    for mode in time alloc;do
        bash "$here/build.sh" "$arm.$mode"
    done
    bash "$here/profile.sh" "$arm"
    bash "$here/fixed.sh" "$repo" "$arm"
    python3 -B "$here/fixed_cost.py" "$arm"
done
bash "$here/witness.sh" "$repo"
if [[ "$1" == refill ]]; then
    if rustup target list --installed | grep -qx thumbv7em-none-eabi; then
        bash "$here/alloc.sh"
    fi
    python3 -B "$here/controls.py" --capture
    python3 -B "$here/compare.py" --capture --fixed-first
else
    python3 -B "$here/compare.py" --capture
    python3 -B "$here/controls.py" --capture
fi
