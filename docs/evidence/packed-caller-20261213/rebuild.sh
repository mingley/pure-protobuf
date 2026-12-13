#!/usr/bin/env bash
# Use the same consumer, two build modes and five profiles as PK-04ac.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
previous="$here/../packed-tail-20261213"
ref=48b0aac8731dc41adc81e83c9d52cad4c9ddce46
case "${1:-}" in
    base) test ! -e src ;;
    trial) test -e src/src/packed.rs && test ! -e trial || exit 1 ;;
    *) echo "Usage: rebuild.sh base|trial" >&2; exit 2 ;;
esac
sed "s/^ref=.*/ref=$ref/" "$previous/rebuild.sh" > rebuild-caller.sh
# Pass this study's directory so the shared driver picks up the caller patch.
bash -c 'source rebuild-caller.sh' "$here/rebuild.sh" "$1"
