#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../../scalar-merge-20261213/profile.sh"
case "$1" in base|trial) rev=$1 ;; *) exit 2 ;; esac
for op in "empty 0" "renamed 5"; do
    sed -e "s/typed merge of six implicit scalars/first child, $op ($rev)/" \
        -e 's/reused destination/fresh message/' -e "s/pbrs typed 6/pbrs $op/" \
        "$prior" > profile.sh
    bash -c 'source profile.sh' "$prior" "$rev"
    if [[ $op == "empty 0" ]]; then mv "$rev.svg" "$rev-empty.svg"; fi
done
