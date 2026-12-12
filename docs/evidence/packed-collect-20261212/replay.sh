#!/usr/bin/env bash
# With no arguments, recheck the saved reports without compiling or downloading.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
evidence="$study/../packed-replace-20261212"
conversion="$study/../packed-conversion-20261212"
compat="$study/../packed-fallback-20261212"
rev=c9e6fb6b3860e384fb6284bdecad85fbcc7cb7a1

# Keep the PK-14h callers, clocks, allocator and comparators unchanged.
source <(sed -n '/^previous=/,/^}/p; /^build_extra() {$/,/^}/p' "$evidence/replay.sh")
if [[ $# == 0 ]]; then
    python3 -B "$evidence/measure.py" "$study/replace.json"
    echo "Identical binary control. Both pbrs labels run the baseline."
    python3 -B "$evidence/measure.py" "$study/identical.json"
    baseline "$study/baseline.json"
    for suffix in '' '-msrv'; do
        python3 -B "$evidence/calls.py" "$study/calls$suffix.json"
        python3 -B "$driver/probe.py" "$study/controls$suffix.json" --controls
    done
    for f in paired long; do
        python3 -B "$prefix/writes.py" "$study/$f.json"
    done
    python3 -B "$large/measure.py" "$study/large.csv.gz" | python3 -B "$conversion/guards.py" "$study"
    exit 0
fi
if [[ $# != 2 || ! $1 =~ ^(generate|stable|minimum)$ ]]; then
    echo "usage: bash replay.sh [generate|stable|minimum DIRECTORY]" >&2
    exit 2
fi

repo=$(git -C "$study" rev-parse --show-toplevel)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-{replace,cache,sibling,empty,fixed,direct}-20261212 \
    docs/evidence/packed-conversion-20261212/{guards.py,flame.py} docs/evidence/packed-fallback-20261212/{replay.sh,list.proto} \
    docs/evidence/writer-prefix-20261212 docs/evidence/kernel-upb-lifecycle-20261207/message-reuse/probe.rs
build=${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}
export PATH="$build:$PATH" CARGO_INCREMENTAL=0
test "$("$build/protoc" --version)" = 'libprotoc 35.1'
if [[ $1 == generate ]]; then
    mkdir -- "$2"
    cd -- "$2"
    source <(sed -n '/^mkdir -p generator\//,/^export CARGO_TARGET_DIR=/p' "$compat/replay.sh")
    for version in base trial; do
        if [[ $version == trial ]]; then
            patch --batch --fuzz=0 -p1 -d generator < "$study/collect.patch"
            generator/scripts/regen-generated.sh
        fi
        generator/scripts/regen-generated.sh --check
        wc -lc generator/src/generated/test_messages_*.rs
        cp "$CARGO_TARGET_DIR/debug/protoc-gen-pbrs" "$version-plugin"
        protoc -I "$compat" --plugin="protoc-gen-pbrs=$PWD/$version-plugin" --pbrs_out=. "$compat/list.proto"
        mv list.rs "$version-list.rs"
    done
    exit 0
fi

cd -- "$2"
test -s trial-list.rs
generated="$PWD/generator/src"
set -- "$1"
source <(sed -n '/^mkdir -- /,/^patch .*siblings.patch/p' "$driver/replay.sh")
patch --batch --fuzz=0 -p1 < "$prefix/prefix.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
source <(sed -n '/^build_consumer() {$/,/^}/p' "$driver/replay.sh")
suffix=
if [[ $1 == minimum ]]; then
    export RUSTUP_TOOLCHAIN=1.85.0
    suffix=-msrv
fi
rustc --version
for version in base trial; do
    if [[ $version == trial ]]; then
        cp "$generated/packed.rs" base/src/
        cp "$generated/codegen/messages.rs" base/src/codegen/
        cp "$generated"/generated/test_messages_*.rs base/src/generated/
        diff -qr base/src "$generated"
    fi
    build_extra "$version"
    if [[ -n $suffix ]]; then
        cargo build --release --locked --manifest-path "$crate/Cargo.toml"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$version.cpu"
        "./$version.cpu" check
        continue
    fi
    build_consumer "$version"
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$version.cg" \
        "./$version.cpu" pbrs built fresh reuse 16 4096
    python3 -B "$conversion/flame.py" "$version.cg"
    if [[ $version == base ]]; then baseline baseline.json --capture; fi
done

python3 -B "$evidence/calls.py" "calls$suffix.json" --capture
python3 -B "$driver/probe.py" "controls$suffix.json" --controls --capture base trial prost
if [[ -n $suffix ]]; then exit 0; fi
python3 -B "$evidence/measure.py" replace.json --capture
python3 -B "$prefix/writes.py" paired.json --capture paired
python3 -B "$prefix/writes.py" long.json --capture long
python3 -B "$large/measure.py" --run large.csv.gz > large.json
python3 -B "$conversion/guards.py" "$PWD" < large.json

# Repeat the same schedule with both pbrs labels pointing at the base binary.
mkdir identical
(
    cd identical
    for mode in cpu alloc; do
        ln -s "../base.replace.$mode" "base.replace.$mode"
        ln -s "../base.replace.$mode" "trial.replace.$mode"
    done
    python3 -B "$evidence/measure.py" ../identical.json --capture
)
