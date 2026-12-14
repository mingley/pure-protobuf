#!/usr/bin/env bash
# Keep the same consumer and inputs. Add two end-to-end operations.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
base=1ec3ec9573b93359e83872e145af91a36ce27bce
cat "$prior/values.rs.inc" "$here/../packed-decode-capacity-20261214/lengths.rs.inc" "$here/../packed-mixed-write-20261214/suffix.rs.inc" > ids.rs.inc
cat "$here/../packed-forwarding-20261214/writes.rs.inc" "$here/after.rs.inc" > writes.rs.inc
sed -e "s/^base=.*/base=$base/" \
    -e 's|"$here/values.rs.inc"|"$PWD/ids.rs.inc"|' -e 's@"$phases/writes.rs.inc"@"$PWD/writes.rs.inc"@' "$prior/build.sh" > compile.sh
bash -c 'source compile.sh' "$prior/build.sh" "$@"
git -C "$here" show "$base:Cargo.lock" | cmp - src/Cargo.lock
git -C "$here" show "$base:src/wire.rs" | cmp - src/src/wire.rs
