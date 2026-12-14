#!/usr/bin/env bash
# Use the same input patterns, timing loops, allocation counter and mirror as PK-04au.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
base=6a68fdab7192fdc2b795b5925e5f3b06c98342d7
cat "$prior/values.rs.inc" "$here/../packed-decode-capacity-20261214/lengths.rs.inc" > ids.rs.inc
sed -e "s/^base=.*/base=$base/" \
    -e 's|"$here/values.rs.inc"|"$PWD/ids.rs.inc"|' "$prior/build.sh" > compile.sh
bash -c 'source compile.sh' "$prior/build.sh" "$@"
git -C "$here" show "$base:Cargo.lock" | cmp - src/Cargo.lock
git -C "$here" show "$base:src/wire.rs" | cmp - src/src/wire.rs
