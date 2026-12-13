#!/usr/bin/env bash
# Assemble the previous three generated consumers from a clean baseline.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-widths-20261213"
sha=ea0aed9e9cf091480341965eb68485efd0d6c775
if [[ ! -e base.rs ]]; then
    # Stop before the earlier study applies its experimental patch.
    sed -e "s/^sha=.*/sha=$sha/" -e '/^cp src\/src\/wire.rs base.rs$/q' "$prior/build.sh" > inputs.sh
    bash -c 'source inputs.sh' "$prior/build.sh"
fi
consumer=src/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for revision in "$@"; do
    dest=.
    patch_file=nine
    case "$revision" in
        inline|loop|after)
            dest=$revision
            patch_file=$revision
            revision=joint
            mkdir -p "$dest"/{groups,segments,controls} ;;
    esac
    case "$revision" in
        base) ;;
        joint|trial)
            cp base.rs trial.rs
            patch --fuzz=0 --batch trial.rs < "$here/$patch_file.patch"
            if [[ "$revision" == joint ]]; then
                # Both branches share the same packed_payload helper.
                sed 's|^start = .*|start = base.index("/// A wide first value")|' \
                    "$prior/dispatch.py" > joint.py
                python3 -B joint.py base.rs trial.rs > joint.rs
            fi ;;
        *) exit 2 ;;
    esac
    cp "$revision.rs" src/src/wire.rs
    for mode in time alloc; do
        flags=()
        if [[ $mode == alloc ]]; then
            if [[ $revision == joint ]]; then break; fi
            flags+=(--features allocations)
        fi
        cargo build --release --locked --bins --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
        cp target/release/pbrs-codec-proof "$dest/groups/$revision.$mode"
        cp target/release/controls "$dest/controls/$revision.$mode"
        cp target/release/segments "$dest/segments/$revision.$mode"
    done
done
