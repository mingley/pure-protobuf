#!/usr/bin/env bash
# Use the same consumer and capture windows as the split-field study.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
driver="$here/../packed-widths-20261213/profile.sh"
case "$1" in
    base|trial) ;;
    *) exit 2 ;;
esac
for shape in readones1 readones4 readones9 readones10 readones16 readpairs4 readnine1 readnegative1;do
    mkdir -p "profiles/$shape"
    cp "$1.time" "profiles/$shape/"
    (
        cd "profiles/$shape"
        args="${shape%%[0-9]*} ${shape##*[!0-9]}"
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$driver" > profile.sh
        bash -c 'source profile.sh' "$driver" "$1"
    )
done
