#!/usr/bin/env bash
# Run from a checkout. The optional output directory must be new.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
prior="$study/../reflection-packed-20261213"
fixed="$study/../reflection-fixed-20261213"
ref="$study/../reflection-person-20261207"
if [[ $# == 0 ]]; then
    python3 -B "$study/report.py" "$study"
    python3 -B "$study/controls.py" "$study" vector
    exec python3 -B "$study/controls.py" "$study" release
fi
if [[ $# != 1 ]]; then echo "usage: bash replay.sh [NEW_DIRECTORY]" >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
base=3464bb2b7a797b526e9598e5a769aca51a2ef556
trial=5a5ccbecf0d93ff9681fe27def02e65bdf547c62
test "$(protoc --version)" = "libprotoc 35.1"
git -C "$repo" diff --quiet "$base" -- docs/evidence/{reflection-packed-20261213,reflection-fixed-20261213,reflection-person-20261207,packed-conversion-20261212}
mkdir -- "$1"
cd -- "$1"
work=$PWD
export CARGO_TARGET_DIR="$work/target" CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_INCREMENTAL=0
for suite in sinks vector; do
    mkdir "$work/$suite"
    cd "$work/$suite"
    mkdir -p probe/src probe/pbrs-0.2.4
    cp "$ref/consumer.toml" probe/Cargo.toml
    printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
    cp "$ref/consumer.lock" probe/Cargo.lock
    cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
    cp "$prior/cases.proto" .
    sed 's/pbrs_codec_proof::main/reflection_screen::batch/g;s/fresh packed setter and first write, 16 words/packed int32, 256 IDs/;s/reused output, 4096 iterations and warm-up/reused output, 256 iterations/' \
        "$study/../packed-conversion-20261212/flame.py" > flame.py
    if [[ $suite == sinks ]]; then
        python3 -B "$study/cases.py"
        sed '/^fn main() {/,$d' "$prior/probe.rs" > probe/src/main.rs
        cat "$study/sinks.rs" >> probe/src/main.rs
        # Same batch, clock and six orders as PK-18c, with 16 sink cases.
        sed 's/== 28/== 16/' "$prior/costs.py" > costs.py
        sed 's/== 28/== 16/' "$prior/study.py" > study.py
    else
        python3 -B "$prior/cases.py"
        cp "$prior"/{costs.py,study.py} .
        cp "$prior/probe.rs" probe/src/main.rs
    fi
    sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" |
        sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
    for label in base trial; do
        git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
            tar -x -C probe/pbrs-0.2.4
        touch probe/pbrs-0.2.4/src/dynamic.rs
        cargo build --release --locked --manifest-path probe/Cargo.toml
        cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.cpu"
        cargo build --release --locked --manifest-path probe/Cargo.toml --features measure-alloc
        cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.alloc"
        python3 -B costs.py "$label" native "$label"
        if [[ $suite == sinks ]]; then
            python3 -B "$study/trace.py" "$label"
            for sink in slice chain; do
                part=$(python3 -B -c 'import json,sys; print(2*(1+list(json.load(open(sys.argv[1]))).index("fixed32/256/"+sys.argv[2])))' "$label.json" "$sink")
                sed "s/packed int32, 256 IDs/fixed32, 256 values on $sink/" flame.py > sink.py
                python3 -B sink.py "$label.cg.$part"
                mv "$label.cg.svg" "$label-$sink.svg"
            done
        fi
    done
    python3 -B costs.py base peer peer
    python3 -B study.py capture
    python3 -B study.py capture repeat
    if [[ $suite == vector ]]; then
        python3 -B "$fixed/check.py" "$PWD"
        python3 -B "$fixed/sizes.py" "$PWD"
    fi
done
python3 -B "$study/report.py" "$work"
python3 -B "$study/controls.py" "$work" vector capture
