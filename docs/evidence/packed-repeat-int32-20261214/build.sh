#!/usr/bin/env bash
# Reuse the generated PK-04ba caller, including the two independent links.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=e149ba3d84318c38626c8dc6f9aef7669f4a2a7d
prior="$here/../packed-forward-int32-20261214/build.sh"
sed "s/^base=.*/base=$base/" "$prior" > prepare.sh.inc
if [[ ${1:-} == new ]]; then
    git -C "$here" show "${2:?supply the candidate commit}:src/lazy.rs" > src/src/lazy.rs
fi
bash -c 'source prepare.sh.inc' "$prior" "$@"
if [[ $1 == old ]]; then
    git -C "$here" show "$base:src/lazy.rs" | cmp - src/src/lazy.rs
fi
