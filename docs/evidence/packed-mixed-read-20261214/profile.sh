#!/usr/bin/env bash
# Run from the build directory. Count only the generated operation.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
(cd "original/$1" && python3 -B "$here/mixed.py" original collect --profile)
(
    cd "$1"
    python3 -B "$here/mixed.py" collect --profile
    prior="$here/../packed-forwarding-20261214/profile.sh"
    sed -e '/^python3 .*collect --profile$/d' \
        -e 's/sharefullforward sharefullfirst/sharelatefirst sharelateread sharelateforward/' \
        -e 's/shared Rpc32, 16 IDs/shared Rpc32, 8 short IDs then 128/' \
        -e 's/}16.cg/}9.cg/' -e 's/"$mode" 16 1000/"$mode" 9 1000/' "$prior" > flame.sh
    bash -c 'source flame.sh' "$prior"
)
mkdir -p "controls/$1"
cd "controls/$1"
for exe in field.time field.alloc; do ln -s "../../$1/$exe" "$exe"; done
python3 -B "$here/mixed.py" controls collect --profile
