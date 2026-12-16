#!/usr/bin/env bash
# Run from a fresh copy of this directory outside the checkout.
set -euo pipefail
: "${root:?absolute path of candidate checkout required}"
base=d42169f4647127eea87e0ec180610470aba4e222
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
bash peer.sh
# The isolated test links this exact baseline rlib while reading candidate sources.
bash isolated.sh base
python3 run.py profile base --n 32 --op unary > base-profile.jsonl
bash flame.sh
for f in pbrs-grpc/src/{client/call,timeout,tower_client,wire/headers}.rs; do
    git -C "$root" show "4ded6a860eca8ae4e30d72a4955a55b2466a7d26:$f" > "src/$f"
done
bash isolated.sh candidate
bash unit.sh > unit.log
bash build.sh candidate
bash run-compare.sh
python3 compact.py > paired.jsonl
