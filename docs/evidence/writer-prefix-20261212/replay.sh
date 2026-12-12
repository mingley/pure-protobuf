#!/usr/bin/env bash
# Reuse the checked TestAllTypesProto3 consumer, clocks and locked peer.
set -euo pipefail
evidence=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$evidence" rev-parse --show-toplevel)
rev=25ddd4a263d5e9b0c4f2957bcf3ab6acd7fcda2f
driver=$(cd "$evidence/../packed-sibling-20261212" && pwd)
old=$(cd "$evidence/../packed-empty-20261212" && pwd)
here=$(cd "$evidence/../packed-fixed-20261212" && pwd)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-{sibling,empty,fixed,direct}-20261212
build=${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}
export PATH="$build:$PATH"
test "$("$build/protoc" --version)" = "libprotoc 35.1"
source <(sed -n '/^mkdir -- /,/^patch .*siblings.patch/p' "$driver/replay.sh")
patch --batch --fuzz=0 -p1 < "$evidence/prefix.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
source <(sed -n '/^build_consumer() {$/,/^}/p' "$driver/replay.sh")

profile() {
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$1.cg" \
        "./$1.cpu" small pbrs prefix-mixed reuse 8
}
build_consumer base
python3 -B "$evidence/writes.py" baseline.json --capture baseline
profile base

mkdir -p generator/{target,third_party}
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock build.rs README.md rustfmt.toml clippy.toml \
    proto vendor src scripts/regen-generated.sh pbrs-grpc protobuf-tonic examples | tar xf - -C generator
ln -s "${PBRS_PROTOBUF_SOURCE:-$repo/third_party/protobuf}" generator/third_party/protobuf
ln -s "$build" generator/target/conformance-build
patch --batch --fuzz=0 -d generator -p1 < "$evidence/writer.patch"
(
    export CARGO_TARGET_DIR="$PWD/generator-target"
    generator/scripts/regen-generated.sh
    generator/scripts/regen-generated.sh --check
)
wc -lc {base,generator}/src/generated/{struct,test_messages_*}.rs
cp generator/src/codegen/parse.rs base/src/codegen/
cp generator/src/generated/*.rs base/src/generated/
diff -qr generator/src base/src
build_consumer trial
python3 -B "$evidence/writes.py" paired.json --capture paired
profile trial
python3 -B "$driver/probe.py" controls.json --controls --capture base trial prost
python3 -B "$evidence/writes.py" long.json --capture long
