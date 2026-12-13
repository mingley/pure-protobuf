#!/usr/bin/env bash
# Keep the same 500/1000 Callgrind windows as PK-04y.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213/profile.sh"
for op in readrear48 readtwo48; do
    mkdir -p "profiles/$op"
    cp base.time first.time trial.time "profiles/$op"
    (
        cd "profiles/$op"
        args="${op%48} 48"
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$prior" > profile.sh
        bash -c 'source profile.sh' "$prior" base first trial
    )
done
