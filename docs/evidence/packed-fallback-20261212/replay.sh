#!/usr/bin/env bash
# Keep generated sources, plugins and the benchmark consumer outside the checkout.
set -euo pipefail
evidence=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$evidence" rev-parse --show-toplevel)
rev=d674ff79fae1bbc1c24dfdc5dca51fb846e4e72f
driver=$(cd "$evidence/../packed-sibling-20261212" && pwd)
old=$(cd "$evidence/../packed-empty-20261212" && pwd)
here=$(cd "$evidence/../packed-fixed-20261212" && pwd)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-{sibling,empty,fixed,direct}-20261212
mode=${2:-full}
[[ "$mode" == modules || "$mode" == full ]] || exit 2
mkdir -- "${1:?pass a new directory}"
cd -- "$1"
build=${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}
export PATH="$build:$PATH" CARGO_INCREMENTAL=0
mkdir -p generator/{target,third_party}
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock build.rs README.md rustfmt.toml clippy.toml \
    proto vendor src scripts/regen-generated.sh pbrs-grpc protobuf-tonic examples | tar xf - -C generator
ln -s "${PBRS_PROTOBUF_SOURCE:-$repo/third_party/protobuf}" generator/third_party/protobuf
ln -s "$build" generator/target/conformance-build
export CARGO_TARGET_DIR="$PWD/generator-target"
for gen in base trial helper; do
    if [[ "$gen" != base ]]; then
        git -C "$repo" show "$rev:src/codegen/encode.rs" > generator/src/codegen/encode.rs
        change=direct
        if [[ "$gen" == helper ]]; then change=helper; fi
        patch --batch --fuzz=0 -d generator -p1 < "$evidence/$change.patch"
        generator/scripts/regen-generated.sh
    fi
    generator/scripts/regen-generated.sh --check
    mkdir "$gen-src"
    cp generator/src/codegen/encode.rs generator/src/generated/test_messages_*.rs "$gen-src/"
    wc -lc "$gen-src"/test_messages_*.rs
    "$build/protoc" -I "$evidence" --plugin="protoc-gen-pbrs=$CARGO_TARGET_DIR/debug/protoc-gen-pbrs" \
        --pbrs_out=. "$evidence/list.proto"
    mv list.rs "$gen-list.rs"
done
if [[ "$mode" == modules ]]; then exit; fi

# Use the same consumer, pinned Prost peer, checks and build flags as PK-14e.
source <(sed -n '/^source .*mkdir base/,/^}/p' "$driver/replay.sh")
build_consumer base
python3 -B "$driver/probe.py" baseline.json --capture base prost --rounds 6 --batches 1500
for gen in trial helper; do
    cp "$gen-src/encode.rs" base/src/codegen/
    cp "$gen-src"/test_messages_*.rs base/src/generated/
    build_consumer "$gen"
    for kind in cpu alloc; do
        objcopy -O binary -j .text "$gen.$kind" "$gen.$kind.text"
    done
done
sha256sum *.text
python3 -B "$driver/probe.py" paired.json --capture base trial prost --rounds 12 --batches 2400
python3 -B "$driver/probe.py" controls.json --controls --capture base trial prost
python3 -B "$driver/probe.py" long.json --capture base trial --rounds 16 --batches 10000 --reuse paired.json
for gen in base trial; do
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$gen.cg" \
        "./$gen.cpu" small pbrs edit-kept reuse 8
done
