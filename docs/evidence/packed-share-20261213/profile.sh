#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213/profile.sh"
for op in frame1025 sharesingle256; do
    mkdir -p "profiles/$op"
    cp "$1.time" "profiles/$op"
    (
        cd "profiles/$op"
        case "$op" in
            frame1025) args="frame 1025" ;;
            sharesingle256) args="sharesingle 256" ;;
        esac
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$prior" > profile.sh
        bash -c 'source profile.sh' "$prior" "$1"
    )
done
