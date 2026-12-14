#!/usr/bin/env bash
# In a clean scratch directory, run with base and then trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
prior="$here/../packed-small-storage-20261213"
ref=c77f09448e04665fecdfa4f49fe514a62c1aeafe
consumer=src/tests/proof/codec_benchmark
case "$1" in
    base)
        sed "s/^ref=.*/ref=$ref/" "$prior/build.sh" > build.sh
        bash -c 'source build.sh' "$prior/build.sh" base ;;
    trial)
        test -x life/base.time
        git -C "$repo" diff "$ref" d511c03b98f48e5c60c88f283d242a22fa31d962 -- src/packed.rs | patch --batch --fuzz=0 -p1 -d src ;;
    initial|boxed)
        test -x life/base.time
        patch --batch --fuzz=0 -p1 -d src < "$here/$1/trial.patch"
        set -- trial ;;
    *) exit 2 ;;
esac
mkdir -p life
{
    sed '/^    if case == "frame"/i\    if let Some(label) = case.strip_prefix("copy") { return lifetime(peer, label, n, iters, tails); }' \
        "$consumer/src/bin/getter.rs"
    cat "$here/lifetime.rs"
} > "$consumer/src/bin/lifetime.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin lifetime --manifest-path "$consumer/Cargo.toml" "${flags[@]}"
    cp target/release/lifetime "life/$1.$mode"
done
cd life
echo 'message,ownership,ids,peer,stage,calls,bytes' > "$1.csv"
for msg in '' rpc; do
    for input in '' share; do
        for n in 0 1 4 16; do
            for peer in pbrs prost; do
                "./$1.alloc" "$peer" "copy${msg}${input}trace" "$n" 1 |
                    sed "s/^/${msg:-ids},${input:-slice},$n,$peer,/" >> "$1.csv"
            done
        done
    done
done
driver="$here/../packed-widths-20261213/profile.sh"
sed -e 's/readrange 256/copyread 1/' -e 's/read 256 int64 IDs, one to ten bytes each/clone after reading one ID/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
