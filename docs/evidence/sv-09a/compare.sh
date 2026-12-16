#!/usr/bin/env bash
# Run from a disposable copy of this directory outside the source tree.
set -euo pipefail
: "${root:?Set root to the checkout with the candidate rpc.rs}"
export root
base=02bdb9dc225729ac5deb47cb9ce645f902c709a7
export CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_TARGET_DIR="$PWD/target"
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml \
    tests/proof/codec_benchmark/src/main.rs docs/evidence/sx-record-counts/flame.py | tar -x -C src
bash build.sh base
python3 run.py profile base --n 32 --op bidi upload > base-profile.jsonl
p=pbrs-grpc/src/server/rpc.rs
cp "$root/$p" "src/$p"
bash build.sh compact
python3 run.py count base compact --n 32 128 --width 54 1024 --rep 3 > count.jsonl
python3 run.py profile compact --n 32 --op bidi upload > compact-profile.jsonl
bash flame.sh
python3 frames.py base compact > frame.jsonl
python3 run.py check base compact --n 32 --stack-size 102400 --width 54 1024 > check.jsonl
python3 run.py stack base compact --n 32 > stack.jsonl
python3 run.py cg base compact --n 32 128 --rep 3 > cg.jsonl
python3 audit.py count.jsonl cg.jsonl stack.jsonl
