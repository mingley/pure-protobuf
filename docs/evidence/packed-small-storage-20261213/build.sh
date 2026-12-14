#!/usr/bin/env bash
# Reuse the same generated reader, profile windows and two ownership modes as PK-04ag.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-split-growth-20261213"
ref=9c51f10c76da58ccefb0a4bc96f80c92a0e7b95c
case "${1:-}" in
    base|trial|outlined|single) ;;
    *) echo "Usage: build.sh base|trial|outlined|single" >&2; exit 2 ;;
esac
export patch_file="$here/$1.patch"
if [[ $1 == outlined || $1 == single ]]; then set -- trial; fi
sed -e "s/^ref=.*/ref=$ref/" -e 's@\$here/\$1.patch@\$patch_file@' \
    -e 's/sharesplit5 sharesplit8/sharethree6 sharesplit5 sharesplit6 sharesplit8/' \
    "$prior/build.sh" > build-reader.sh
bash -c 'source build-reader.sh' "$prior/build.sh" "$1"
