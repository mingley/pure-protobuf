#!/usr/bin/env bash
# Run from a new output directory in the order base, condition, guarded.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
consumer=src/tests/proof/codec_benchmark
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
revision=trial
case "$1" in
    base)
        revision=base
        prior="$here/../packed-widths-20261213/build.sh"
        sed -e 's/^sha=.*/sha=936de747ad19002e9b88f36540d248af6208805f/' \
            -e '/^cp src\/src\/wire.rs base.rs$/q' "$prior" > inputs.sh
        bash -c 'source inputs.sh' "$prior"
        mkdir empty ;;
    condition)
        patch --batch --fuzz=0 -p1 -d src < "$here/empty.patch" ;;
    guarded)
        mkdir condition
        mv empty segments controls paths.json profiles condition/
        for suite in empty segments controls; do
            mkdir "$suite"
            cp "condition/$suite/"base.{time,alloc} "$suite/"
        done
        patch --batch --fuzz=0 -R -p1 -d src < "$here/empty.patch"
        patch --batch --fuzz=0 -p1 -d src < "$here/guarded.patch" ;;
    *) exit 2 ;;
esac
build_consumers() {
    local mode suite
    local -a bins=() flags=()
    for suite in "$@"; do bins+=(--bin "$suite"); done
    for mode in time alloc; do
        if [[ $mode == alloc ]]; then flags=(--features allocations); fi
        cargo build --release --locked "${bins[@]}" --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
        for suite in "$@"; do
            cp "target/release/$suite" "$suite/$revision.$mode"
        done
    done
}
build_consumers segments controls
{
    sed '/^fn main()/,$d' "$consumer/src/bin/segments.rs"
    sed -n '/^fn read_pbrs(/,/^fn main()/p' "$consumer/src/main.rs" | sed '$d'
    cat "$here/empty.rs"
} > "$consumer/src/bin/empty.rs"
sha256sum --check "$here/sources.sha256"
build_consumers empty
bash "$here/profile.sh" "$revision"
