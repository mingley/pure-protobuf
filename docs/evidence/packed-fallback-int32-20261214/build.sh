#!/usr/bin/env bash
# Keep the PK-04ay consumer unchanged on the new base.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-forward-int32-20261214/build.sh"
base=6026cdb5da8b8c6da3689d9f8f6d88595f95cabe
sed "s/^base=.*/base=$base/" "$prior" > prepare-fallback.sh
bash -c 'source prepare-fallback.sh' "$prior" "$@"
git -C "$here" show "$base:src/lazy.rs" | cmp - src/src/lazy.rs
