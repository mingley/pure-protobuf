#!/usr/bin/env bash
# Run in merge/ on the same binaries as direct.py.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
driver="$here/../packed-widths-20261213/profile.sh"
for shape in "wire fresh 2" "wire reserved 8" "slice reserved 8"; do
    folder="profiles/${shape// /}"
    mkdir -p "$folder"
    cp base.time trial.time "$folder/"
    (
        cd "$folder"
        sed -e "s/pbrs readrange 256/$shape/" \
            -e "s/read 256 int64 IDs, one to ten bytes each/$shape/" "$driver" > profile.sh
        bash -c 'source profile.sh' "$driver" base trial
    )
done
