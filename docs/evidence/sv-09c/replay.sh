#!/usr/bin/env bash
# Run from a disposable copy of this evidence directory outside the checkout.
set -euo pipefail
: "${root:?Set root to the absolute path of a checkout containing c1637bc}"
base=c1637bccf34338f8907bb07937c2f8c1c10655c4
p=pbrs-grpc/src/server/rpc.rs
q=pbrs-grpc/src/server/connection.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml \
    tests/proof/codec_benchmark/src/main.rs docs/evidence/sx-record-counts/flame.py | tar -x -C src
for helper in probe.rs build.sh run.py flame.sh audit.py; do
    git -C "$root" show "$base:docs/evidence/sv-09a/$helper" > "$helper"
done
for helper in layout.sh tests.sh; do
    git -C "$root" show "$base:docs/evidence/sv-09b/$helper" > "$helper"
done
cpu=${CPU:-2}
measure() {
    python3 run.py "$@" --client "$cpu" --server "$cpu"
}
bash build.sh base
cp "src/$p" base/rpc.rs
cp "src/$q" base/connection.rs
bash layout.sh > base-layout.jsonl
measure profile base --n 32 --op unary download > base-profile.jsonl
bash flame.sh
gzip -1 base-*.profile
patch -d src --batch -p1 < held.patch
for file in "$p" "$q"; do
    grep "  src/$file$" hashes.txt | sha256sum --check
done
bash build.sh shared
bash layout.sh > shared-layout.jsonl
bash tests.sh > tests.log
measure count base shared --n 32 512 --width 54 1024 --rep 5 > count.jsonl
python3 stages.py base shared > stages.jsonl
taskset -c "$cpu" python3 idle.py base shared > idle.jsonl
measure check base --n 32 --stack-size 102400 --width 54 1024 > base-check.jsonl
measure check base shared --n 32 --stack-size 106496 --width 54 1024 > check-104.jsonl
measure profile shared --n 32 --op unary download > shared-profile.jsonl
bash flame.sh
gzip -1 shared-*.profile
python3 sites.py > sites.jsonl
sha256sum base/{count,time,rpc.rs,connection.rs} shared/{count,time} "src/$p" "src/$q" src/Cargo.lock > rebuilt.txt
measure cg base shared --n 32 128 --op unary download upload bidi --rep 3 > cg.jsonl
measure stack base shared --n 32 > stack.jsonl
python3 audit.py stack.jsonl
python3 gate.py
