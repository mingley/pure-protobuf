#!/usr/bin/env bash
# Start in a fresh directory. Each trial builds on the same exported runtime.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-mask-20261213"
repo=$(git -C "$here" rev-parse --show-toplevel)
ref=06c03fe8afb7c498595bdebb94343e0ba8e2d3b4
label=base
case "${1:-}" in
    base)
        # Keep the generated consumer and all dependencies fixed.
        git -C "$repo" diff --exit-code 6eec0c70a488899d83a11e2f005fe1de92a855b3 "$ref" \
            -- Cargo.toml Cargo.lock build.rs tests/proof/codec_benchmark
        sed "s/^ref=.*/ref=$ref/" "$prior/build.sh" > get.sh
        bash -c 'source get.sh' "$prior/build.sh" base ;;
    trial|outlined)
        label=trial
        test -x base.time && test -x base.alloc
        sha256sum --check "$prior/sources.sha256"
        test -f get.sh && test -f src/src/wire.rs && test ! -e "$1"
        git -C "$repo" show "$ref:src/wire.rs" > src/src/wire.rs
        patch --batch --fuzz=0 -p1 -d src < "$here/$1.patch"
        export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
        mkdir "$1"
        cp base.time base.alloc "$1/"
        for dir in profiles/*; do
            mkdir -p "$1/$dir"
            cp "$dir"/base-{1000.svg,profile.json} "$1/$dir/"
        done
        for mode in time alloc; do
            flags=()
            if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
            cargo build --locked --release --bin getter \
                --manifest-path src/tests/proof/codec_benchmark/Cargo.toml "${flags[@]}"
            cp target/release/getter "$1/trial.$mode"
        done
        cd "$1" ;;
    *) echo 'Usage: rebuild.sh base|trial|outlined' >&2; exit 2 ;;
esac

for shape in readrear45 readrear46 readrear48 readrear49 readnegative256; do
    mkdir -p "profiles/$shape"
    cp "$label.time" "profiles/$shape"
    (
        cd "profiles/$shape"
        args="${shape%%[0-9]*} ${shape##*[!0-9]}"
        driver="$here/../packed-widths-20261213/profile.sh"
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$driver" > profile.sh
        bash -c 'source profile.sh' "$driver" "$label"
    )
done
