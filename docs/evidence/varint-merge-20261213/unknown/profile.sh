#!/usr/bin/env bash
# Run inside the normal link directory after a fresh build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../../scalar-merge-20261213/profile.sh"
case "$1" in base|trial) rev=$1 ;; *) exit 2 ;; esac
for group in 1 80; do
    sed -e "s/typed merge of six implicit scalars/mixed IDs, $group per call ($rev)/" \
        -e "s/pbrs typed 6/pbrs split $group/" "$prior" > profile.sh
    bash -c 'source profile.sh' "$prior" "$rev"
    mv "$rev.svg" "$rev-$group.svg"
done
