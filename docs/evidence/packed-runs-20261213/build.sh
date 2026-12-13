#!/usr/bin/env bash
# Build the checked-in proof consumer with the grouped-read driver.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
sha=77b9daac24135312a11b72a2e78ce4a29c20848f
if [[ $# != 1 && ( $# != 2 || ! ${2:-} =~ ^(direct|guarded)$ ) ]]; then
    echo "usage: bash build.sh NEW_DIRECTORY [direct|guarded]" >&2
    exit 2
fi
destination=${1:?pass a new build directory}
mkdir -- "$destination"
cd -- "$destination"
mkdir src
git -C "$repo" archive "$sha" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
consumer=src/tests/proof/codec_benchmark
cp "$here/../packed-construction-20261211/validate.rs" validate.rs
for study in packed-decode-20261211 packed-boundaries-20261211 packed-wide-reads-20261211; do
    patch --batch --fuzz=0 -p1 < "$here/../$study/inputs.patch"
done
mv "$consumer/src/main.rs" original.rs
{
    sed '/^fn sum(/,$d' original.rs
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
} > prefix.rs
{
    cat prefix.rs
    sed '/^fn main()/,$d' validate.rs
    cat "$here/groups.rs"
} > groups.rs
mkdir groups
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0

build_drivers() {
    local revision=$1 suite mode flags
    for suite in "${drivers[@]}"; do
        cp "$suite.rs" "$consumer/src/main.rs"
        for mode in time alloc; do
            flags=(--bin pbrs-codec-proof)
            if [[ $suite == controls ]]; then flags+=(--bin segments); fi
            if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
            cargo build --release --locked --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
            cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$suite/$revision.$mode"
            if [[ $suite == controls ]]; then
                cp "$CARGO_TARGET_DIR/release/segments" "segments/$revision.$mode"
            fi
        done
    done
}

drivers=(groups)
if [[ $# == 1 ]]; then
    build_drivers base
    exit
fi
mkdir -p controls segments "$consumer/src/bin"
cat prefix.rs validate.rs > controls.rs
{
    sed '/^fn main()/,$d' controls.rs
    cat "$here/../packed-segments-20261212/segments.rs"
} > "$consumer/src/bin/segments.rs"
echo "f3c5aa30e9194aae4effed021118ec752812281b2a459799554ae0bbed5bc1f3  controls.rs" | sha256sum --check -
echo "2631ed9fbcbb9ec049c7b63c5e3b2beea937fe4c091cb88e36ce6bef86078b74  $consumer/src/bin/segments.rs" | sha256sum --check -
drivers+=(controls)
build_drivers base
patch --batch --fuzz=0 -d src -p1 < "$here/$2/loop.patch"
build_drivers trial
