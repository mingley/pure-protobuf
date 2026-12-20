#!/usr/bin/env bash
# Build the second arm with the same wrappers and an incremental patch.
set -euo pipefail
out=${1:?new absolute output directory}
here=$(cd "$(dirname "$0")" && pwd)
stage=$out-arm
[[ $out == /* && ! -e $out && ! -e $stage && ! -e $out-inputs ]]
mkdir -p "$stage/sparse"
cp "$here/.."/{driver.rs,heap.rs,peer-owners.c,ownership.rs,build.sh,screen.py,report.py,verify.sh} "$stage/"
cp "$here"/{build.sh,extra.rs,raw.sh} "$stage/sparse/"
cat "$here"/{sparse.patch,owned.patch} > "$stage/sparse/sparse.patch"
cat "$here"/{raw.rs,raw_owned.rs} > "$stage/sparse/raw.rs"
bash "$stage/sparse/build.sh" "$@"
sha256sum "$here"/{sparse.patch,owned.patch,owned.sh,raw.rs,raw_owned.rs} >> "$out/versions.txt"
