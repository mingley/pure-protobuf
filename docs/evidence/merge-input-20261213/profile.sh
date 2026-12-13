#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../scalar-merge-20261213/profile.sh"
case ${1-} in
    "") ops=(fresh split typed); title="encode and merge shuffled IDs" ;;
    copy) ops=(encode encoderef copy copyref read); title="merge shuffled IDs" ;;
    *) echo "Usage: bash profile.sh [copy]" >&2; exit 2 ;;
esac
for op in "${ops[@]}"; do
    sed -e "s/typed merge of six implicit scalars/$title ($op)/" \
        -e "s/pbrs typed 6/pbrs $op 279/" "$prior" > profile.sh
    bash -c 'source profile.sh' "$prior" normal
    mv normal.svg "$op.svg"
done
