#!/usr/bin/env bash
# Run the base and trial steps in order from the same fresh directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
previous="$here/../packed-mask-20261213"
repo=$(git -C "$here" rev-parse --show-toplevel)
source_commit=cb211504ce0fba0ac5b98188fb05da76bbd8c32f

case "${1:-}" in
    base)
        # Reuse the checked generated client and the byte-identical runtime.
        git -C "$repo" diff --exit-code 6eec0c70a488899d83a11e2f005fe1de92a855b3 "$source_commit" \
            -- src Cargo.toml Cargo.lock build.rs tests/proof/codec_benchmark
        bash "$previous/build.sh" base ;;
    trial)
        test -x base.time && test -x base.alloc || exit 1
        git -C "$repo" show "$source_commit:src/wire.rs" | cmp - src/src/wire.rs
        sha256sum --check "$previous/sources.sha256"
        patch --batch --fuzz=0 -p1 -d src < "$here/trial.patch"
        export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
        for mode in time alloc; do
            flags=()
            if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
            cargo build --locked --release --bin getter \
                --manifest-path src/tests/proof/codec_benchmark/Cargo.toml "${flags[@]}"
            cp target/release/getter "trial.$mode"
        done ;;
    *) echo 'Usage: rebuild.sh base|trial' >&2; exit 2 ;;
esac

for shape in readrear48 readtwo48 readnegative256; do
    mkdir -p "profiles/$shape"
    cp "$1.time" "profiles/$shape"
    (
        cd "profiles/$shape"
        args="${shape%%[0-9]*} ${shape##*[!0-9]}"
        driver="$here/../packed-widths-20261213/profile.sh"
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$driver" > profile.sh
        bash -c 'source profile.sh' "$driver" "$1"
    )
done
