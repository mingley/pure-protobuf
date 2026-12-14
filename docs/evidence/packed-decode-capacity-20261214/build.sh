#!/usr/bin/env bash
# Keep PK-04as's original and extended consumers, compiler and Cargo lock.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
base=ab6a6e33958646d1961d34e90fbae38c4605e61d
cat "$prior/values.rs.inc" "$here/lengths.rs.inc" > ids.rs.inc
sed -e "s/^base=.*/base=$base/" \
    -e 's|src/packed.rs|src/wire.rs|g' \
    -e 's|"$here/values.rs.inc"|"$PWD/ids.rs.inc"|' "$prior/build.sh" > compile.sh
bash -c 'source compile.sh' "$prior/build.sh" "$@"
git -C "$here" show "$base:Cargo.lock" | cmp - src/Cargo.lock
grep -q 'strip(&mut mode, "front")' src/tests/proof/codec_benchmark/src/bin/field.rs
