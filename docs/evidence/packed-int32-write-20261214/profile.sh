#!/usr/bin/env bash
# Run from the build directory after each revision. Use PK-04ar's flame graphs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
(cd "original/$1" && python3 -B "$here/int32.py" original collect --profile)
cd "$1"
python3 -B "$here/int32.py" collect --profile
prior="$here/../packed-forwarding-20261214/profile.sh"
sed '/^python3 .*collect --profile$/d' "$prior" > flame.sh
bash -c 'source flame.sh' "$prior"
