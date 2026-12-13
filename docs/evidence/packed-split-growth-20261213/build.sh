#!/usr/bin/env bash
# Use one exported workspace, generated bindings and Cargo lock for both builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
ref=b8403d82f9dd4d6f44a28b8ee01bf90da65088f6
prior="$here/../packed-mask-20261213"
consumer=src/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
case "${1:-}" in
    base)
        test ! -e src
        git -C "$repo" diff --exit-code 6eec0c70a488899d83a11e2f005fe1de92a855b3 "$ref" \
            -- Cargo.toml Cargo.lock build.rs tests/proof/codec_benchmark
        sed -e "s/^ref=.*/ref=$ref/" -e '/^export CARGO_TARGET_DIR/,$d' "$prior/build.sh" > prep.sh
        bash -c 'source prep.sh' "$prior/build.sh" base
        patch --fuzz=0 --batch -p1 -d "$consumer/src/bin" < "$here/proof.patch" ;;
    trial|scan|prefix)
        test -x base.time && test -x base.alloc && test ! -e trial
        mkdir trial
        cp base.time base.alloc trial/
        patch --batch --fuzz=0 -p1 -d src < "$here/$1.patch"
        set -- trial ;;
    *) echo "Usage: build.sh base|trial|scan|prefix" >&2; exit 2 ;;
esac
sha256sum --check "$here/proof.sha256"
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin getter --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/getter "$1.$mode"
done
if [[ $1 == trial ]]; then
    cp -a profiles trial/
    mv trial.time trial.alloc trial/
    cd trial
fi
driver="$here/../packed-widths-20261213/profile.sh"
for shape in sharesplit4 sharesplit5 sharesplit8 sharethree9 shareeight16 shareeight24; do
    mkdir -p "profiles/$shape"
    cp "$1.time" "profiles/$shape/"
    (
        cd "profiles/$shape"
        args="${shape%%[0-9]*} ${shape##*[!0-9]}"
        sed -e "s/readrange 256/$args/" -e "s/read 256 int64 IDs, one to ten bytes each/$args/" \
            "$driver" > profile.sh
        bash -c 'source profile.sh' "$driver" "$1"
    )
done
