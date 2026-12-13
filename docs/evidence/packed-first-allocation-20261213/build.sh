#!/usr/bin/env bash
# Reuse the same generated reader, profile windows and two ownership modes as PK-04af.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-split-growth-20261213"
ref=7182f5597e9c19cdf710610a3eb0cdcd76ab544e
case "${1:-}" in
    base|trial|validate|tail) ;;
    *) echo "Usage: build.sh base|trial|validate|tail" >&2; exit 2 ;;
esac
export patch_file="$here/$1.patch"
if [[ $1 == validate || $1 == tail ]]; then set -- trial; fi
sed -e "s/^ref=.*/ref=$ref/" -e 's@\$here/\$1.patch@\$patch_file@' \
    -e 's/sharesplit5 sharesplit8/sharethree6 sharesplit5 sharesplit6 sharesplit8/' \
    "$prior/build.sh" > build-reader.sh
bash -c 'source build-reader.sh' "$prior/build.sh" "$1"
