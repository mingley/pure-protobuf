#!/usr/bin/env bash
# Use base then trial for the public API. Use screen then one named alternative for a runtime trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-split-growth-20261213"
lifetime="$here/../packed-lifetime-20261214"
ref=34ad218a2d2175c4f5671eb92f547198c5f36a7f
consumer=src/tests/proof/codec_benchmark
export PREPARE_COPY=no
case "$1" in
    base|screen)
        # Git archives preserve source mtimes. Reusing an old target can
        # silently link a previously compiled runtime from a later revision.
        if [[ -e target ]]; then
            echo "Start with an empty build directory" >&2
            exit 2
        fi
        sed -e "s/^ref=.*/ref=$ref/" -e '/^for mode in /,$d' "$prior/build.sh" > prepare-reader.sh
        bash -c 'source prepare-reader.sh' "$prior/build.sh" base
        # Add int32 versions of the existing Ids and Rpc to the scratch schema.
        schema=src/proto/codec_cases.proto
        sed -n '/^message Ids {/,/^}/p; /^message Rpc {/,/^}/p' "$schema" |
            sed -e 's/ {$/32 {/' -e 's/repeated int64/repeated int32/' > extra.proto
        cat extra.proto >> "$schema"
        mkdir owners
        touch "owners/$1.input"
        {
            sed '/^    if case == "frame"/i\    if peer == "hold" { return retention32(case, n); }\n    if let Some(label) = case.strip_prefix("copy") { return lifetime(peer, label, n, iters, tails); }' \
                "$consumer/src/bin/getter.rs"
            sed -e '/^    match mode {/r '"$here/windows.rs" \
                -e 's/ids: values.ids,/ids: values.ids.into_iter().map(|v| v as i32).collect(),/' \
                -e 's/|m| m.ids().iter().sum()/|m| m.ids().iter().map(i64::from).sum()/' \
                -e 's/|m| m.ids.iter().sum()/|m| m.ids.iter().copied().map(i64::from).sum()/' \
                -e 's/compare!(Ids)/compare!(Ids32)/; s/compare!(Rpc)/compare!(Rpc32)/' \
                "$lifetime/lifetime.rs"
            echo
            cat "$here/owners.rs"
        } > "$consumer/src/bin/owners.rs"
        if [[ $1 == screen ]]; then
            set -- base
        else
            patch --batch --fuzz=0 -p1 -d "$consumer/src/bin" < "$here/prepare.patch"
        fi ;;
    trial)
        test -x owners/base.time && test -f owners/base.input || exit 2
        export PREPARE_COPY=yes ;;
    early|late|split|leaf|direct)
        test -x owners/base.time && test -f owners/screen.input || exit 2
        patch --batch --fuzz=0 -p1 -d src < "$here/$1/trial.patch"
        set -- trial ;;
    *) exit 2 ;;
esac
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin owners --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/owners "owners/$1.$mode"
done
cd owners
driver="$here/../packed-widths-20261213/profile.sh"
sed -e 's/readrange 256/copyshareread 1/' -e 's/read 256 int64 IDs, one to ten bytes each/clone after reading one shared int32 ID/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
