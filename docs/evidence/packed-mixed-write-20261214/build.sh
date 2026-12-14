#!/usr/bin/env bash
# Add suffix controls to the PK-04aw inputs. Keep the generated consumer fixed.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-int32-write-20261214"
base=2213ac4edf8d7bee09772aebc49bb7a8bac8017f
cat "$prior/values.rs.inc" "$here/../packed-decode-capacity-20261214/lengths.rs.inc" "$here/suffix.rs.inc" > ids.rs.inc
sed -e "s/^base=.*/base=$base/" \
    -e 's|"$here/values.rs.inc"|"$PWD/ids.rs.inc"|' "$prior/build.sh" > compile.sh
bash -c 'source compile.sh' "$prior/build.sh" "$@"
git -C "$here" show "$base:Cargo.lock" | cmp - src/Cargo.lock
git -C "$here" show "$base:src/wire.rs" | cmp - src/src/wire.rs
