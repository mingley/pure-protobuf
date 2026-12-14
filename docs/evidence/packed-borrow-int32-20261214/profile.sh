#!/usr/bin/env bash
# Run from the build directory. Count only the generated operation.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
(cd "original/$1" && python3 -B "$here/borrow.py" original collect --profile)
(
    cd "$1"
    python3 -B "$here/borrow.py" collect --profile
    prior="$here/../packed-forwarding-20261214/profile.sh"
    sed -e '/^python3 .*collect --profile$/d' \
        -e 's/sharefullforward sharefullfirst/latefirst lateforward lateagain latethenedit latethenread sharelastnegfirst sharelateforward/' \
        -e 's/shared Rpc32, 16 IDs/Rpc32, 8 short IDs then a wider ID/' \
        -e 's/}16.cg/}9.cg/' -e 's/"$mode" 16 1000/"$mode" 9 1000/' "$prior" > flame.sh
    bash -c 'source flame.sh' "$prior"
)
for group in controls; do
    (
        mkdir -p "$group/$1"
        cd "$group/$1"
        for exe in field.time field.alloc; do ln -s "../../$1/$exe" "$exe"; done
        python3 -B "$here/borrow.py" "$group" collect --profile
    )
done
