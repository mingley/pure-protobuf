#!/usr/bin/env bash
# Run base once in an empty directory, then one of trial, inline or early.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=76b4f770b34bf562c91553a1250661431f17b5a6
prior="$here/../packed-clone-owners-20261214/build.sh"
client=src/tests/proof/codec_benchmark
case "${1:-}" in
    base)
        sed -e "s/^ref=.*/ref=$base/" -e '/^export CARGO_TARGET_DIR/,$d' "$prior" > prep.sh
        bash -c 'source prep.sh' "$prior" screen
        mkdir sparse ;;
    trial|inline|early)
        test -x sparse/base.time && test ! -f sparse/trial.time || exit 2
        if [[ $1 == inline ]]; then
            patch --batch --fuzz=0 -d src -p1 < "$here/inline/layout.patch"
        elif [[ $1 == early ]]; then
            gzip -dc "$here/early/dirty.patch.gz" | patch --batch --fuzz=0 -d src -p1
        else
            git -C "$repo" diff "$base" a9910a80c8b6db1475397f8a4469879f10a643c3 -- src/codegen/messages.rs src/generated | patch --batch --fuzz=0 -d src -p1
        fi
        set -- trial ;;
    *) exit 2 ;;
esac
reader="$client/src/bin/getter.rs"
{
    sed '/^\/\/ Use a reproducible/,$d' "$reader"
    sed -n '/^fn run(/,/^use pbrs::rt::Bytes;/p' "$reader"
    cat "$here/sparse.rs"
} > "$client/src/bin/sparse.rs"
export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    cargo build --locked --release --bin sparse --manifest-path "$client/Cargo.toml" "${flags[@]}"
    cp target/release/sparse "sparse/$1.$mode"
done
cargo test --locked --release --bin sparse --manifest-path "$client/Cargo.toml" fresh_setter_and_clone_match_prost -- --exact
cd sparse
"./$1.time" sizes > "$1-sizes.json"
"./$1.alloc" sizes | cmp - "$1-sizes.json"
driver="$here/../packed-widths-20261213/profile.sh"
sed -e 's/readrange 256/set 0/' -e 's/read 256 int64 IDs, one to ten bytes each/set an empty packed int32 field on a fresh Rpc32/' \
    "$driver" > profile.sh
bash -c 'source profile.sh' "$driver" "$1"
