#!/usr/bin/env bash
# In a scratch checkout, run the PK-04as upb/C++ comparison with 112 extra rows.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
test -d tests && test ! -e tests/packed_int32_peers.rs
PBRS_PACKED_ORACLE=$(mktemp)
export PBRS_PACKED_ORACLE
sed 's/lines().count(), 700/lines().count(), 812/' "$prior/peers.rs" > tests/packed_int32_peers.rs
trap 'rm tests/packed_int32_peers.rs "$PBRS_PACKED_ORACLE"' EXIT
sed '/^def cases():$/r '"$here/negatives.py.inc" "$prior/peers.py" |
    python3 -B - > "$PBRS_PACKED_ORACLE"
wc -l "$PBRS_PACKED_ORACLE"
grep -c ':error:error$' "$PBRS_PACKED_ORACLE"
cargo test --locked -p pbrs --test packed_int32_peers
