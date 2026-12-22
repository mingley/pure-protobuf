#!/usr/bin/env bash
# Only the export receives patches. All runtime and generated probes are test-only.
set -euo pipefail
out=${1:?new absolute output directory}
here=$(cd "$(dirname "$0")" && pwd)
s=$(cd "$here/.." && pwd)
stage=$out-arm
[[ $out == /* && ! -e $out && ! -e $stage && ! -e $out-inputs ]]
mkdir -p "$stage/sparse"
cp "$s/.."/{driver.rs,heap.rs,peer-owners.c,ownership.rs,build.sh,screen.py,report.py,verify.sh} "$stage/"
cp "$s"/{build.sh,raw.sh} "$stage/sparse/"
cat "$s"/{sparse.patch,owned.patch,promotion/promotion.patch} "$here/pages.patch" > "$stage/sparse/sparse.patch"
cat "$s"/{raw.rs,raw_owned.rs,promotion/raw.rs} "$here/raw.rs" > "$stage/sparse/raw.rs"
cat "$s"/{extra.rs,promotion/threads.rs} "$here/threads.rs" > "$stage/sparse/extra.rs"
bash "$stage/sparse/build.sh" "$@"
sha256sum "$s"/{sparse.patch,owned.patch,raw.rs,raw_owned.rs,extra.rs,controls.py,raw.sh} \
    "$s/promotion"/{promotion.patch,raw.rs,threads.rs} \
    "$here"/{build.sh,pages.patch,raw.rs,threads.rs} >> "$out/versions.txt"
