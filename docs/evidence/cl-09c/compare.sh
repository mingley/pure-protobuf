#!/usr/bin/env bash
# Run in a fresh directory outside the candidate checkout.
set -euo pipefail
: "${root:?absolute candidate checkout required}"
base=c1637bccf34338f8907bb07937c2f8c1c10655c4
export CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_TARGET_DIR="$PWD/target"
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml \
    tests/proof/codec_benchmark/src/main.rs docs/evidence/sx-record-counts/flame.py \
    docs/evidence/sv-09a | tar -x -C src
cp src/docs/evidence/sv-09a/{probe.rs,build.sh,flame.sh,run.py} .
patch -p1 < probe.patch
bash build.sh base
python3 run.py profile base --n 32 --op upload --messages 16 > base-profile.jsonl
bash flame.sh
p=pbrs-grpc/src/stream.rs
git -C "$root" show a1ee1658e206f6ec5997f416bcd3e9e9a7368f5e:"$p" > "src/$p"
bash build.sh candidate
python3 run.py profile candidate --n 32 --op upload --messages 16 > candidate-profile.jsonl
bash flame.sh
bash measure.sh
