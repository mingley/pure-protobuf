#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213/profile.sh"
for op in sharesingle16 readfront41 readones48; do
    mkdir -p "profiles/$op"
    cp "$1.time" "profiles/$op"
    (
        cd "profiles/$op"
        case "$op" in
            readfront41) args="readfront 41" ;;
            readones48) args="readones 48" ;;
            sharesingle16) args="sharesingle 16" ;;
        esac
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$prior" > profile.sh
        bash -c 'source profile.sh' "$prior" "$1"
    )
done
