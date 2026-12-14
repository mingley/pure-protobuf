#!/usr/bin/env bash
# Run from the scratch build directory after each revision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in old|new) ;; *) echo "expected old or new" >&2; exit 2 ;; esac
(cd "original/$1" && python3 -B "$here/negative.py" original collect --profile)
mkdir -p "boundaries/$1"
(
    cd "boundaries/$1"
    for exe in field.time field.alloc mirror; do ln -s "../../$1/$exe" "$exe"; done
    python3 -B "$here/negative.py" boundaries collect --profile
)
cd "$1"
python3 -B "$here/negative.py" collect --profile
prior="$here/../packed-forwarding-20261214/profile.sh"
sed -e '/^python3 .*collect --profile$/d' \
    -e 's/sharefullforward sharefullfirst/sharenegativefullforward sharenegativefullfirst/' \
    -e 's/shared Rpc32, 16 IDs/shared Rpc32, 16 negative IDs/' "$prior" > flame.sh
bash -c 'source flame.sh' "$prior"
