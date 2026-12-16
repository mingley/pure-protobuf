#!/usr/bin/env bash
# Regenerate both consumers or check the saved samples offline.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
evidence=${EVIDENCE:-"$here/.."}
export PYTHONPATH="$evidence/packed-split-20261216:$evidence/repeated-extend-20261212"
run() {
    local extra=()
    if [[ $trial == refined ]];then extra+=(--all);fi
    python3 -B "$here/cost.py" "$@"
    (cd mixed; python3 -B "$here/mixed-cost.py" "$@")
    python3 -B "$here/times.py" "$@"
    (cd recheck; python3 -B "$here/recheck.py" "${extra[@]}" "$@")
}
if [[ $# == 0 ]];then
    for trial in first refined;do
        echo "$trial"
        (cd "$here/$trial";run)
    done
    exit
fi
repo=$(git -C "$evidence" rev-parse --show-toplevel)
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
trial=${2:-refined}
mkdir "$1"
cd "$1"
rev=574b01d915c824591d25639a51a794d9dba575d5
sed "s/^rev=.*/rev=$rev/" "$evidence/packed-push-20261216/prepare.sh" >prep.sh
bash prep.sh "$repo"
bash build.sh fixture.time
mixed="$repo/docs/evidence/packed-output-20261212"
mkdir mixed
driver=mixed/driver.rs
sed '/^fn sum(/,$d' main.rs.orig > "$driver"
sed '/^fn main()/,$d;s/f: impl Fn()/mut f: impl FnMut()/' \
    "$mixed/../repeated-extend-20261212/append.rs" >> "$driver"
sed -e "/^    match op.as_str() {/r $mixed/../packed-mutation-20261212/mutation.rs" \
    -e "/^    match op.as_str() {/r $mixed/encode.rs" \
    "$mixed/../repeated-copy-20261212/copy.rs" >> "$driver"
bash "$here/build.sh" base
(cd src && patch -p1 <"$here/$trial/candidate.patch")
bash "$here/build.sh" new
mkdir recheck
(cd recheck;ln -s ../base.time .;ln -s ../new.time .)
run --capture
