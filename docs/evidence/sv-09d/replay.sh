#!/usr/bin/env bash
# Use a disposable copy of this directory outside a checkout.
set -euo pipefail
: "${root:?Set root to a checkout containing 141f243}"
base=141f2434e892f9ac433e24653ef02e51634e0c57
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml \
    tests/proof/codec_benchmark/src/main.rs docs/evidence/sx-record-counts/flame.py | tar -x -C src
for helper in probe.rs build.sh run.py flame.sh; do
    git -C "$root" show "$base:docs/evidence/sv-09a/$helper" > "$helper"
done
patch --batch -p1 < probe.patch
sed -i 's/--release --bin/--release --features prost --bin/' build.sh
cpu=${CPU:-2}
measure() {
    python3 run.py "$@" --client "$cpu" --server "$cpu"
}
ops=(burst tight download unary bidi)
bash build.sh base
measure profile base --op burst tight --n 32 --width 1024 > base-profile.jsonl
measure count base --op "${ops[@]}" --width 54 1024 --n 32 512 --rep 1 > base-count.jsonl
bash flame.sh
gzip -1 base-*.profile
for name in stream.rs server/drain.rs; do cp "src/pbrs-grpc/src/$name" base/; done
patch --batch -d src -p1 < candidate.patch
grep ' src/pbrs-grpc/src/' hashes.txt | sha256sum --check
bash build.sh terminal
bash tests.sh >tests.log
measure check base terminal --op "${ops[@]}" --width 54 1024 --n 32 --stack-size 106496 > check.jsonl
measure profile terminal --op burst tight --n 32 --width 1024 > terminal-profile.jsonl
bash flame.sh
gzip -1 terminal-*.profile
python3 attrib.py > edges.jsonl
measure count base terminal --op "${ops[@]}" --width 54 1024 --n 32 512 --rep 3 > count.jsonl
measure cg base terminal --op burst tight --width 1024 --n 32 128 --rep 3 > cg.jsonl
measure cg base terminal --op download unary bidi --width 1024 --n 32 128 --rep 3 >> cg.jsonl
sha256sum base/{count,time,stream.rs,drain.rs} terminal/{count,time} \
    src/pbrs-grpc/src/{stream.rs,server/drain.rs} src/Cargo.lock > rebuilt.txt
python3 gate.py
