#!/usr/bin/env bash
# Keep the PK-04az consumer unchanged on the new base.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-forward-int32-20261214/build.sh"
base=a77de11dfdb5458ae3e6c65a495e42d880f02078
sed "s/^base=.*/base=$base/" "$prior" > prepare-fallback.sh
bash -c 'source prepare-fallback.sh' "$prior" "$@"
git -C "$here" show "$base:src/lazy.rs" | cmp - src/src/lazy.rs
