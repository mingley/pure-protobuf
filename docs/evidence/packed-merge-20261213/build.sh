#!/usr/bin/env bash
# Build an unchanged generated consumer and profile the split-field shapes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
previous="$here/../packed-tail-20261213"
ref=c3bcc6b8ac1ddc29d751bc4b2995d6d7915aeb25
case "${1:-}" in
    base) test ! -e src ;;
    trial|first) test -e src/src/packed.rs && test ! -e trial || exit 1 ;;
    *) echo "Usage: build.sh base|trial|first" >&2; exit 2 ;;
esac
sed -e "s/^ref=.*/ref=$ref/" \
    -e 's/^for shape in readrear45 .*$/for shape in sharesingle16 sharesplit16 shareeight16 shareeight256 slicesplit16; do/' \
    "$previous/rebuild.sh" > build-generated.sh
if [[ "$1" == first ]]; then
    sed -i 's/\$1\.patch/first.patch/' build-generated.sh
    set -- trial
fi
bash -c 'source build-generated.sh' "$here/build.sh" "$1"
