#!/usr/bin/env bash
# Run from a disposable copy of this evidence directory outside the checkout.
set -euo pipefail
: "${root:?Set root to an absolute checkout containing the candidate rpc.rs}"
base=d42169f4647127eea87e0ec180610470aba4e222
p=pbrs-grpc/src/server/rpc.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
mkdir src
git -C "$root" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    pbrs-grpc protobuf-tonic examples rustfmt.toml \
    tests/proof/codec_benchmark/src/main.rs docs/evidence/sx-record-counts/flame.py | tar -x -C src
for helper in probe.rs build.sh run.py flame.sh audit.py frames.py; do
    git -C "$root" show "$base:docs/evidence/sv-09a/$helper" > "$helper"
done
# The inlined writer has no independent symbol in the second binary.
sed 's/, "write_bidi_response"} <= seen/} <= seen/' frames.py > poll-frames.py
bash build.sh base
cp "src/$p" base/rpc.rs
bash layout.sh > base-layout.jsonl
python3 run.py profile base --n 32 --op bidi upload > base-profile.jsonl
python3 frames.py base > base-frame.jsonl
bash flame.sh
git -C "$root" show "4af3a36f6e69553eca138524b21df6d1ce2b8ec2:$p" > "src/$p"
echo "0f510f2ee2fee2c0fa89ea49b4b7bf6e9d16335ffc14c2f9067316cbe9ee864b  src/$p" | sha256sum --check
bash build.sh owned
bash layout.sh > owned-layout.jsonl
bash tests.sh > tests.log
python3 run.py count base owned --n 32 128 --width 54 1024 --rep 3 > owned-count.jsonl
python3 poll-frames.py base owned > frame.jsonl
python3 moves.py frame.jsonl > moves.jsonl
python3 run.py check base owned --n 32 --stack-size 102400 --width 54 1024 > check.jsonl
python3 run.py profile owned --n 32 --op bidi upload > owned-profile.jsonl
bash flame.sh
sha256sum base/{count,time,rpc.rs} owned/{count,time} "src/$p" src/Cargo.lock > hashes.txt
python3 run.py cg base owned --n 32 128 --op bidi --rep 3 > cg.jsonl
python3 run.py cg base owned --n 32 128 --op upload unary download --rep 3 >> cg.jsonl
python3 run.py stack base owned --n 32 > stack.jsonl
python3 audit.py stack.jsonl
python3 gate.py
# Separate-core timing requires idle CPUs 0 and 3 and is optional.
if [[ "${TIME_RPC:-0}" == 1 ]]; then
    python3 run.py time base owned --op upload bidi unary download --n 12000 --rep 5 \
        --client 0 --server 3 > time.jsonl
    python3 audit.py time.jsonl
    python3 triplets.py > triplets.jsonl
    python3 paired.py > paired.jsonl
fi
