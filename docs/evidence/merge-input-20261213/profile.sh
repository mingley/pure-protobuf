#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../scalar-merge-20261213/profile.sh"
for op in fresh split typed; do
    sed -e "s/typed merge of six implicit scalars/encode and merge shuffled IDs ($op)/" \
        -e "s/pbrs typed 6/pbrs $op 279/" "$prior" > profile.sh
    bash -c 'source profile.sh' "$prior" normal
    mv normal.svg "$op.svg"
done
