#!/usr/bin/env bash
# Add 264 cases to the PK-04aw upb and C++ reference check.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
test -d tests && test ! -e tests/packed_int32_peers.rs
PBRS_PACKED_ORACLE=$(mktemp)
export PBRS_PACKED_ORACLE
sed 's/lines().count(), 700/lines().count(), 1488/' "$prior/peers.rs" > tests/packed_int32_peers.rs
trap 'rm tests/packed_int32_peers.rs "$PBRS_PACKED_ORACLE"' EXIT
sed -e '/^def cases():$/r '"$here/suffix.py.inc" \
    -e '/^def cases():$/r '"$here/../packed-mixed-read-20261214/mixed.py.inc" \
    -e '/^def cases():$/r '"$here/../packed-short-read-20261214/short.py.inc" \
    -e '/^def cases():$/r '"$here/../packed-decode-capacity-20261214/thresholds.py.inc" \
    -e '/^def cases():$/r '"$here/../packed-negative-int32-20261214/negatives.py.inc" \
    "$prior/peers.py" | python3 -B - > "$PBRS_PACKED_ORACLE"
wc -l "$PBRS_PACKED_ORACLE"
grep -c ':error:error$' "$PBRS_PACKED_ORACLE"
cargo test --locked -p pbrs --test packed_int32_peers
