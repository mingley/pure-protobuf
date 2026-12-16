#!/usr/bin/env bash
# With no argument only read archived samples. Give a new output path to rebuild.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
evidence=$(dirname "$here")
export PYTHONPATH="$evidence/packed-split-20261216:$evidence/packed-first-write-20261216:$evidence/repeated-extend-20261212"
if [[ $# == 0 ]]; then
    for run in inline outlined; do
        (cd "$here/$run"; python3 -B "$here/check.py")
    done
    exit
fi
repo=$(git -C "$here" rev-parse --show-toplevel)
rev=b4c4ea10127cd63f580805c17abc98e2726a3b96
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=1
mkdir "$1"
cd "$1"
sed "s/^rev=.*/rev=$rev/" "$evidence/packed-push-20261216/prepare.sh" > prep.sh
bash prep.sh "$repo"
if [[ -z ${CACHE:-} ]]; then
    bash build.sh fixture.time
    export CACHE="$PWD/target/release/build"
fi
sed -i 's/^    verify();$/    if case == "verify" {\n        verify();\n        return;\n    }/' src/tests/proof/codec_benchmark/src/main.rs
sed '/^compile mixed/,$d' "$evidence/packed-first-write-20261216/build.sh" > build-id.sh
sed 's/generated setter, 16 int64 IDs/parse two runs of 8 int64 IDs/' flame.py > graph.py
build() {
    local arm=$1
    bash build-id.sh "$arm"
    for tool in time alloc; do "./$arm.$tool" pbrs verify 1 1; done
    valgrind --quiet --tool=callgrind --collect-atstart=no --toggle-collect=packed_window \
        --compress-pos=no --compress-strings=no --separate-callers=12 \
        --callgrind-out-file="$arm.cg" "./$arm.time" pbrs segments 8 1000
    python3 -B graph.py "$arm.cg"
}
build base
for run in inline outlined; do
    mkdir "$run"
    cp -r src base.time base.alloc build-id.sh graph.py "$run"
    (
        cd "$run"
        (cd src; patch -p1 < "$here/$run/candidate.patch")
        build new
        taskset -c "${CPU:?select a quiet CPU}" python3 -B "$here/check.py" --capture
    )
done
