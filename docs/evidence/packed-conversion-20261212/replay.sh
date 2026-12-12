#!/usr/bin/env bash
# With no arguments only the saved data is read. Fresh builds use a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
evidence="$study/../packed-replace-20261212"
rev=fb300fb2a582167ddfd66f4ef237d650d0ec3474
# Reuse the exact PK-14h peers, baseline, clocks and allocator.
source <(sed -n '/^previous=/,/^}/p; /^build_extra() {$/,/^}/p' "$evidence/replay.sh")

if [[ $# == 0 ]]; then
    python3 -B "$evidence/measure.py" "$study/replace.json"
    baseline "$study/baseline.json"
    for suffix in '' '-msrv'; do
        python3 -B "$evidence/calls.py" "$study/calls$suffix.json"
        python3 -B "$driver/probe.py" "$study/controls$suffix.json" --controls
    done
    for f in paired long; do
        python3 -B "$prefix/writes.py" "$study/$f.json"
    done
    python3 -B "$large/measure.py" "$study/large.csv.gz" | python3 -B "$study/guards.py"
    exit 0
fi

if [[ $# -gt 2 || ( $# -eq 2 && $2 != --msrv ) ]]; then
    echo "usage: bash replay.sh [NEW_DIRECTORY [--msrv]]" >&2
    exit 2
fi
repo=$(git -C "$study" rev-parse --show-toplevel)
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-replace-20261212/{replay.sh,replace.rs,measure.py,calls.py} \
    docs/evidence/packed-{cache,sibling,empty,fixed,direct}-20261212 \
    docs/evidence/writer-prefix-20261212 docs/evidence/kernel-upb-lifecycle-20261207/message-reuse/probe.rs
export PATH="${PBRS_PROTOBUF_BUILD:-"$repo/target/conformance-build"}:$PATH"
test "$(protoc --version)" = "libprotoc 35.1"
source <(sed -n '/^mkdir -- /,/^patch .*siblings.patch/p' "$driver/replay.sh")
patch --batch --fuzz=0 -p1 < "$prefix/prefix.patch"
cat small.rs "$driver/phases.rs" >> "$entry"
source <(sed -n '/^build_consumer() {$/,/^}/p' "$driver/replay.sh")
suffix=
if [[ ${2:-} == --msrv ]]; then
    export RUSTUP_TOOLCHAIN=1.85.0
    suffix=-msrv
fi
rustc --version
for version in base trial; do
    if [[ $version == trial ]]; then
        patch --batch --fuzz=0 -d base -p1 < "$study/conversion.patch"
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
    python3 -B "$study/flame.py" "$version.cg"
    if [[ $version == base ]]; then baseline baseline.json --capture; fi
done
python3 -B "$evidence/calls.py" "calls$suffix.json" --capture
python3 -B "$driver/probe.py" "controls$suffix.json" --controls --capture base trial prost
if [[ -n $suffix ]]; then exit 0; fi
python3 -B "$evidence/measure.py" replace.json --capture
python3 -B "$prefix/writes.py" paired.json --capture paired
python3 -B "$prefix/writes.py" long.json --capture long
python3 -B "$large/measure.py" --run large.csv.gz > large.json
python3 -B "$study/guards.py" "$PWD" < large.json
