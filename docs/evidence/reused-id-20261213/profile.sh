#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../scalar-merge-20261213/profile.sh"
sed -e 's/typed merge of six implicit scalars/encode a four-byte int64 and merge from a reused vector/' \
    -e 's/pbrs typed 6/pbrs reuse 1/' "$prior" > profile.sh
bash -c 'source profile.sh' "$prior" "$1"
