#!/usr/bin/env bash
# No arguments replays the archived results without compiling or running a workload.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../reflection-packed-20261213"
if [[ $# == 0 ]]; then
    report=$(mktemp -d)
    trap 'rm -rf -- "$report"' EXIT
    cp "$study"/{base,trial,peer,runs,repeat}.json "$prior/study.py" "$report/"
    python3 -B "$report/study.py"
    python3 -B "$report/study.py" repeat
    python3 -B "$study/check.py" "$report"
    echo "Independent rebuild"
    cp "$study/alternate-runs.json" "$report/runs.json"
    cp "$study/alternate-repeat.json" "$report/repeat.json"
    python3 -B "$report/study.py"
    python3 -B "$report/study.py" repeat
    python3 -B "$study/check.py" "$report"
    exit
fi
if [[ $# != 1 ]]; then echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
ref="$study/../reflection-person-20261207"
base=ed00088f0e0c21af21719647c9b20dbbab835ae5
trial=0af591cbf0c2678ea7d1c0de6715095bccc5965c
test "$(protoc --version)" = "libprotoc 35.1"
git -C "$repo" diff --quiet "$base" -- docs/evidence/reflection-packed-20261213/ docs/evidence/reflection-person-20261207/{consumer.toml,consumer.lock,pool-reuse/{meter.rs,pool_paths.rs}} docs/evidence/packed-conversion-20261212/flame.py vendor/google/rust/test/extensions.proto
mkdir -- "$1"
cd -- "$1"
mkdir -p probe/src probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
cp "$prior/cases.proto" .
python3 -B "$prior/cases.py"
cp "$prior/probe.rs" probe/src/main.rs
sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" | sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
sed 's/pbrs_codec_proof::main/reflection_screen::batch/g;s/fresh packed setter and first write, 16 words/packed int32, 256 IDs/;s/reused output, 4096 iterations and warm-up/reused output, 256 iterations/' \
    "$study/../packed-conversion-20261212/flame.py" > flame.py
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for label in base trial; do
    git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin | tar -x -C probe/pbrs-0.2.4
    touch probe/pbrs-0.2.4/src/dynamic.rs
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen
    cp target/release/reflection-screen "$label.cpu"
    cargo build --locked --release --manifest-path probe/Cargo.toml --bin reflection-screen --features measure-alloc
    cp target/release/reflection-screen "$label.alloc"
    python3 -B "$prior/costs.py" "$label" native "$label"
done
python3 -B "$prior/costs.py" base peer peer
python3 -B "$prior/study.py" capture
python3 -B "$prior/study.py" capture repeat

# Dump-after batches are numbered 2, 4, ... in the probe's case order.
for label in base trial; do
    for kind in words double; do
        part=$(python3 -B -c 'import json, sys; print(2 * (list(json.load(open(sys.argv[1]))).index(sys.argv[2]) + 1))' "$label.json" "$kind/reuse")
        sed "s/packed int32, 256 IDs/packed $kind, 256 elements/" flame.py > fixed.py
        python3 -B fixed.py "$label.cg.$part"
        mv "$label.cg.svg" "$label-$kind.svg"
    done
done

python3 -B "$study/check.py" "$PWD"
