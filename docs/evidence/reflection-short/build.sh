#!/usr/bin/env bash
# Build the same standalone Cargo consumer with three pinned library revisions.
set -euo pipefail
if [[ $# != 1 ]]; then echo "usage: bash build.sh NEW_DIRECTORY" >&2; exit 2; fi
study=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$study" rev-parse --show-toplevel)
prior="$study/../reflection-packed-20261213"
ref="$study/../reflection-person-20261207"
old=3464bb2b7a797b526e9598e5a769aca51a2ef556
grouped=5a5ccbecf0d93ff9681fe27def02e65bdf547c62
current=ddafbf05939a39c8a11a6ec62e10a7c5af3af55b
git -C "$repo" diff --quiet "$current" -- docs/evidence/{reflection-packed-20261213,reflection-person-20261207}
test "$(protoc --version)" = "libprotoc 35.1"
mkdir -- "$1"
cd -- "$1"
mkdir -p probe/src probe/pbrs-0.2.4
cp "$ref/consumer.toml" probe/Cargo.toml
printf '\n[features]\nmeasure-alloc = []\n' >> probe/Cargo.toml
cp "$ref/consumer.lock" probe/Cargo.lock
cp "$ref/pool-reuse/meter.rs" probe/src/meter.rs
cp "$prior/cases.proto" .
python3 -B "$prior/cases.py"
python3 -B "$study/inputs.py"
sed -n '/^fn clock() -> u64 {/,/^}/p' "$ref/pool-reuse/pool_paths.rs" |
    sed '1i#[cfg(not(feature = "measure-alloc"))]' >> probe/src/main.rs
export CARGO_INCREMENTAL=0
for debug in 1 0; do
    export CARGO_PROFILE_RELEASE_DEBUG=$debug CARGO_TARGET_DIR="$PWD/target-$debug"
    for label in old grouped current; do
        git -C "$repo" archive "${!label}" Cargo.toml build.rs README.md src vendor/google/conformance_fds.bin |
            tar -x -C probe/pbrs-0.2.4
        # Archive timestamps can go backwards. Force a fresh pbrs and consumer.
        touch probe/pbrs-0.2.4/src/dynamic.rs
        cargo build --locked --release --manifest-path probe/Cargo.toml
        cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.$debug"
        if [[ "$debug" == 1 ]]; then
            cargo build --locked --release --manifest-path probe/Cargo.toml --features measure-alloc
            cp "$CARGO_TARGET_DIR/release/reflection-screen" "$label.alloc"
        fi
    done
done
