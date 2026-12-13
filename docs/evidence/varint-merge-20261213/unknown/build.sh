#!/usr/bin/env bash
# From one scratch directory run base, then trial.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
root="$here/../.."
pin=d41a388529593e995d17430dbd58fb899bfd27ad
crate=src/tests/proof/codec_benchmark
rev=${1:-}
case "$rev" in
    base)
        mkdir src normal shuffled
        git -C "$repo" archive "$pin" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark | tar -xf - -C src
        mkdir -p "$crate/src/bin"
        {
            sed '/^fn sum(/,$d' "$crate/src/main.rs"
            sed -n '/^\/\/ One indirect dispatch/,/^fn main()/ { /^fn main()/!p; }' \
                "$root/packed-construction-20261211/packed.rs"
            sed -n '/^fn sample(/,/^}/p' "$root/scalar-merge-20261213/merge.rs"
            cat "$here/../widths.rs" "$here/controls.rs"
            sed '/^    let args: Vec<_>/a\    if args[1] == "pbrs" \&\& !args[2].starts_with("split") { return control(\&args); }' \
                "$here/../splits/splits.rs"
        } > "$crate/src/bin/splits.rs"
        ;;
    trial)
        test -s normal/base.json
        test -s normal/base-1.svg
        patch --batch --fuzz=0 -s -p1 -d src < "$here/outline.patch"
        test "$(git hash-object src/src/codegen/parse.rs)" = 4e4cd55c53b3e61f12fe9d251520647b7648dbbd
        touch "$crate/build.rs"
        ;;
    *) exit 2 ;;
esac
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
build=(cargo rustc --locked --release --manifest-path "$crate/Cargo.toml" --bin splits)
for mode in time alloc; do
    flags=()
    if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
    for link in normal shuffled; do
        if [[ $link == shuffled ]]; then
            flags+=(-- -C 'link-arg=-Wl,--shuffle-sections=.text.*=73')
        fi
        "${build[@]}" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/splits" "$link/$rev.$mode"
        "$link/$rev.$mode" verify > mixed.bin
        echo "73ee3836108c27d8a33a633f90454e6338d84c864ec6d97f9a1525362fc44026  mixed.bin" | sha256sum -c -
        for case in empty one unknown wrong group mixed truncated mismatch; do
            "$link/$rev.$mode" pbrs "$case" 1 1000 > /dev/null
        done
        if [[ $mode == time ]]; then
            size -A "$link/$rev.time" | awk '$1==".text" {print $2}' > "$link/$rev.text"
            test -s "$link/$rev.text"
        fi
    done
done
