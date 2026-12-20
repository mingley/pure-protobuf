#!/usr/bin/env bash
# Keep all archived wrappers and drivers unchanged. The third patch runs
# only in the generated export. The extra probes compile only under test.
set -euo pipefail
out=${1:?new absolute output directory}
here=$(cd "$(dirname "$0")" && pwd)
s=$(cd "$here/.." && pwd)
stage=$out-arm
[[ $out == /* && ! -e $out && ! -e $stage && ! -e $out-inputs ]]
mkdir -p "$stage/sparse"
cp "$s/.."/{driver.rs,heap.rs,peer-owners.c,ownership.rs,build.sh,screen.py,report.py,verify.sh} "$stage/"
cp "$s"/{build.sh,raw.sh} "$stage/sparse/"
cat "$s"/{sparse.patch,owned.patch} "$here/promotion.patch" > "$stage/sparse/sparse.patch"
cat "$s"/{raw.rs,raw_owned.rs} "$here/raw.rs" > "$stage/sparse/raw.rs"
cat "$s/extra.rs" "$here/threads.rs" > "$stage/sparse/extra.rs"
bash "$stage/sparse/build.sh" "$@"
sha256sum "$s"/{sparse.patch,owned.patch,raw.rs,raw_owned.rs,extra.rs,controls.py,raw.sh} \
    "$here"/{build.sh,promotion.patch,raw.rs,threads.rs} >> "$out/versions.txt"
