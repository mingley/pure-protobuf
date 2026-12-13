#!/usr/bin/env bash
# Run inside a new output directory. The checked-out runtime is never modified.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
sha=281bf08f88b3d17f1728f8330368420cb41801be
mkdir src groups controls segments
git -C "$repo" archive "$sha" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
consumer=src/tests/proof/codec_benchmark
mkdir -p "$consumer/src/bin"
cp "$here/../packed-construction-20261211/validate.rs" validate.rs
for study in packed-decode-20261211 packed-boundaries-20261211 packed-wide-reads-20261211; do
    patch --batch --fuzz=0 -p1 < "$here/../$study/inputs.patch"
done
{
    sed '/^fn sum(/,$d' "$consumer/src/main.rs"
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
} > prefix.rs
{
    cat prefix.rs
    sed '/^fn main()/,$d' validate.rs
    cat "$here/../packed-runs-20261213/groups.rs"
} > "$consumer/src/main.rs"
cat prefix.rs validate.rs > "$consumer/src/bin/controls.rs"
{
    sed '/^fn main()/,$d' "$consumer/src/bin/controls.rs"
    cat "$here/../packed-segments-20261212/segments.rs"
} > "$consumer/src/bin/segments.rs"
echo "7b4d198c8cc0e7f9280d479a374996beacbdb202b5e448422c34f5c52a03e36c  $consumer/src/main.rs" | sha256sum --check -
echo "f3c5aa30e9194aae4effed021118ec752812281b2a459799554ae0bbed5bc1f3  $consumer/src/bin/controls.rs" | sha256sum --check -
echo "2631ed9fbcbb9ec049c7b63c5e3b2beea937fe4c091cb88e36ce6bef86078b74  $consumer/src/bin/segments.rs" | sha256sum --check -

cp src/src/wire.rs base.rs
patch --batch --fuzz=0 -d src -p1 < "$here/pair.patch"
cp src/src/wire.rs trial.rs
python3 -B "$here/dispatch.py" base.rs trial.rs > joint.rs
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for revision in joint trial base; do
    cp "$revision.rs" src/src/wire.rs
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then
            if [[ $revision == joint ]]; then break; fi
            flags+=(--features allocations)
        fi
        cargo build --release --locked --bins --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
        cp target/release/pbrs-codec-proof "groups/$revision.$mode"
        cp target/release/controls "controls/$revision.$mode"
        cp target/release/segments "segments/$revision.$mode"
    done
done
