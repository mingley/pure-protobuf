#!/usr/bin/env bash
# Use a new absolute output path. Run from the pure-protobuf checkout root.
set -euo pipefail
export root="$PWD"
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?set an absolute output directory}
[[ "$out" == /* && ( $# == 1 || ( $# == 2 && $2 == --prepare ) ) ]]
cpu=${CPU:-0}
base=3e860a7296937750d72f52c1d247d3cf78fe3ed6
d="$root/docs/evidence/sv-09e"
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1
export CARGO_TARGET_DIR="$out/target" TMPDIR="$out"
unset PYTHONOPTIMIZE MODES LD_PRELOAD BENCH_ALLOC_FILE
mkdir "$out"
cp "$d"/{setup.sh,build.sh,probe.rs,live.rs,run.py,gate.py} "$out/"
cp "$here"/{server.patch,verify.rs,stacks.py} "$out/"
cd "$out"
sed -i "s/^base=.*/base=$base/" setup.sh
sed -i -e 's/build --offline/build -j1 --offline/' -e 's/server\/{deadline,/server\/{connection,deadline,/' build.sh
python3 -B - "$here/pins.json" <<'PYTHON'
import hashlib, json, sys
from pathlib import Path
for name, expected in json.loads(Path(sys.argv[1]).read_text())["scripts"].items():
    assert hashlib.sha256(Path(name).read_bytes()).hexdigest() == expected, name
PYTHON
taskset -c "$cpu" bash setup.sh
(cd src && sha256sum -c "$d/candidate.sha256")
for arm in base candidate; do
    if [[ "$arm" == candidate ]]; then
        patch -d src --batch --fuzz=0 -p1 < server.patch
    fi
    (cd src && sha256sum pbrs-grpc/src/server/{connection,deadline,dispatch,router,rpc}.rs \
        pbrs-grpc/src/client/streaming.rs Cargo.lock) > "$arm.sha256"
    python3 -B - "$here/pins.json" "$arm" <<'PYTHON'
import json, sys
from pathlib import Path
arm = sys.argv[2]
sources = {path: digest for digest, path in
           (line.split() for line in Path(arm + ".sha256").read_text().splitlines())}
assert sources == json.loads(Path(sys.argv[1]).read_text())[arm]["sources"]
PYTHON
    if [[ ${2:-} == --prepare ]]; then continue; fi
    taskset -c "$cpu" bash build.sh "$arm"
    for mode in count time; do
        expected=$(awk -v file="$mode.rs" '$2 == file {print $1}' "$d/assembled.sha256")
        actual=$(awk 'NR == 2 {print $1}' "$arm/$mode.sha256")
        [[ -n "$expected" && "$actual" == "$expected" ]]
    done
    build=target/release/build
    args=()
    for dir in "$build"/*/*/out; do args+=("-Ldependency=$dir"); done
    tokio=("$build"/tokio/*/out/libtokio-*.rlib)
    lib=("$build"/pbrs-grpc/*/out/libpbrs_grpc-*.rlib)
    [[ ${#tokio[@]} == 1 && ${#lib[@]} == 1 ]]
    taskset -c "$cpu" rustc --edition=2024 -C codegen-units=16 --crate-name verify \
        "${args[@]}" --extern "pbrs_grpc=${lib[0]}" --extern "tokio=${tokio[0]}" verify.rs -o "$arm/verify"
    sha256sum "$arm/verify" "${lib[0]}" > "$arm-verify.sha256"
    taskset -c "$cpu" timeout 40 "$arm/verify" > "$arm-verify.log"
done
if [[ ${2:-} == --prepare ]]; then exit 0; fi
cmp base-verify.log candidate-verify.log
sha256sum base/{count,time} candidate/{count,time} > binaries.sha256
measure() {
    taskset -c "$cpu" python3 -B run.py "$1" base candidate --client "$cpu" --server "$cpu" --dispatch single router "${@:2}"
}
measure check --n 4 > check.jsonl
measure count --rep 3 --n 32 512 > count.jsonl
measure cg --rep 1 > cg1.jsonl
measure cg --rep 2 --offset 1 > cg2.jsonl
sha256sum -c binaries.sha256
python3 -B gate.py cg1.jsonl cg2.jsonl count.jsonl --dispatch single router | tee both.jsonl
taskset -c "$cpu" python3 -B stacks.py "$PWD/run.py" "$cpu" > stacks.jsonl
