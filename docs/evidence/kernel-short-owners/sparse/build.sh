#!/usr/bin/env bash
# Reuse the archived compiler, drivers and checks with a new source revision,
# one patch and additional test-only code. Leave both input trees unchanged.
set -euo pipefail
out=${1:?new absolute output directory}
here=$(cd "$(dirname "$0")" && pwd)
orig=$(cd "$here/.." && pwd)
stage=$out-inputs
[[ $out == /* && ! -e $out && ! -e $stage ]]
mkdir -p "$stage"
cp "$orig"/{driver.rs,heap.rs,peer-owners.c,screen.py,report.py,verify.sh} "$stage/"
cat "$orig/ownership.rs" "$here/extra.rs" > "$stage/ownership.rs"
cp "$here/sparse.patch" "$stage/"
sed -e 's/^rev=.*/rev=353b28fc32ee77022d7f00cb2420cb8a1ca40ec6/' \
    -e 's/mixed\.patch/sparse.patch/g' "$orig/build.sh" > "$stage/build.sh"
bash "$stage/build.sh" "$@"
sha256sum "$here"/{build.sh,extra.rs} >> "$out/versions.txt"
