#!/usr/bin/env bash
# From the completed trial's scratch directory. Compare public Config::bytes
# with the same baseline executables, removing both parts of the trial first.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir selected
cp -a src selected/src
cd selected
ln -s ../base base
(cd src && git apply --reverse "$here/trial.patch")
for file in src/codegen/parse.rs src/rt.rs; do
    git -C "$here" show "b0796d3396bc2a59c73a87e767397de6c6b795fe:$file" | cmp - "src/$file"
done
consumer=src/tests/proof/codec_benchmark
sed -i '/^    pbrs::codegen::Config::new()/a\        .bytes([".cases.Batch.chunks"])' "$consumer/build.rs"
for bin in field mirror; do
    sed -i '/+ m.chunks()$/,+3 s/touch(s.as_bytes())/touch(s)/' "$consumer/src/bin/$bin.rs"
done
bash "$here/build.sh" bounded
bash "$here/retain.sh" bounded selected
