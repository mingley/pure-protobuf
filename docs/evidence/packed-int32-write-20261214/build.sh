#!/usr/bin/env bash
# Start in an empty scratch directory, with a full checkout alongside it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=6ae62ab53f0ba2fb572f9e7149666564a2ae96e8
prior="$here/../packed-byte-sibling-20261214"
phases="$here/../packed-forwarding-20261214"
consumer=src/tests/proof/codec_benchmark
field="$consumer/src/bin/field.rs"
case "${1:-}" in
    old)
        # Generate the exact original schema and consumer, on the new base.
        sed -e "s/^base=.*/base=$base/" -e '/^mkdir "\$1"$/,$d' "$prior/build.sh" > prepare.sh
        bash -c 'source prepare.sh' "$prior/build.sh" old
        git -C "$repo" show "$base:src/packed.rs" | cmp - src/src/packed.rs
        cp "$field" original.rs
        mkdir original
        ;;
    new)
        test -f old/work.json.gz
        git -C "$repo" show "${2:?supply a candidate commit}:src/packed.rs" > src/src/packed.rs
        ;;
    *) echo "usage: bash build.sh old or bash build.sh new COMMIT" >&2; exit 2 ;;
esac

export CARGO_TARGET_DIR="$PWD/target" CARGO_INCREMENTAL=0
compile() {
    local out="$1"
    local args=(--locked --release --manifest-path "$consumer/Cargo.toml")
    mkdir "$out"
    cp "$field" "$consumer/src/bin/mirror.rs"
    cargo build "${args[@]}" --bin field --bin mirror
    cp target/release/field "$out/field.time"
    cp target/release/mirror "$out/mirror"
    cargo build "${args[@]}" --bin field --features allocations
    cp target/release/field "$out/field.alloc"
    for exe in field.time mirror field.alloc; do
        "$out/$exe" check
        "$out/$exe" live | diff -u "$prior/owners.txt" -
    done
}

cp original.rs "$field"
compile "original/$1"

# Allow Selected in the full fixture. Add the separate write loops, then
# change only input values for width controls. Compare canonical bytes as usual.
sed -e '/^        assert_eq!(shape, "rpc");$/d' \
    -e '/^    match mode {$/r '"$phases/writes.rs.inc" \
    -e '/^    let ids: Vec<_> = /r '"$here/values.rs.inc" \
    -e 's/assert!(n < 127 /assert!((n < 127 || width == 0) /' \
    original.rs > "$field"
compile "$1"
if [[ $1 == new ]]; then
    for folder in . original; do
        ln -s new/field.time "$folder/field.time"
        ln -s new/field.alloc "$folder/field.alloc"
    done
fi
