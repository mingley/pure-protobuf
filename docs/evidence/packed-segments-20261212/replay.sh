#!/usr/bin/env bash
# Rebuild a pair from the pinned checkout and measure owned generated consumers.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base=992aefab43b26d543a35ac3d94a094ccf5cfa78e
trial=${1:?select verify or an archived patch}
case "$trial" in
    verify) base=075c1927fcbedf5e0b5365cd1dbf5f94a8781218 ;;
    reuse|separate) ;;
    *) echo "Unknown trial" >&2; exit 2 ;;
esac
mkdir -- "${2:?pass a new output directory}"
cd "$2"
mkdir src
git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
consumer=src/tests/proof/codec_benchmark
mv "$consumer/src/main.rs" main.rs.orig
cp "$proof/validate.rs" validate.rs
patch --batch --fuzz=0 -p1 < "$prev/inputs.patch"
patch --batch --fuzz=0 -p1 < "$here/../packed-boundaries-20261211/inputs.patch"
wide="$here/../packed-wide-reads-20261211"
patch --batch --fuzz=0 -p1 < "$wide/inputs.patch"
{
    sed '/^fn sum(/,$d' main.rs.orig
    sed -n '/^\/\/ One indirect/,/^fn main()/p' "$proof/packed.rs" | sed '$d'
    cat validate.rs
} > "$consumer/src/main.rs"
echo "f3c5aa30e9194aae4effed021118ec752812281b2a459799554ae0bbed5bc1f3  $consumer/src/main.rs" | sha256sum --check -
mkdir -p "$consumer/src/bin" segments
{
    sed '/^fn main()/,$d' "$consumer/src/main.rs"
    cat "$here/segments.rs"
} > segments.rs
echo "2631ed9fbcbb9ec049c7b63c5e3b2beea937fe4c091cb88e36ce6bef86078b74  segments.rs" | sha256sum --check -
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target"
if [[ $trial == verify ]]; then
    cp segments.rs "$consumer/src/bin/segments.rs"
    cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin segments
    for mode in parse read append; do
        for layout in single split eight mixed; do
            for n in 16 256; do
                for peer in pbrs prost; do
                    "$CARGO_TARGET_DIR/release/segments" "$peer" "$mode$layout" "$n" 1 >/dev/null
                done
                echo "Passed $mode$layout$n"
            done
        done
    done
    exit 0
fi

build_consumer() {
    local bin="$1" dir="$2" name="$3" mode
    local -a args
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin "$bin" "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/$bin" "$dir/$name.$mode"
    done
}

for name in base "$trial"; do
    if [[ $name != base ]]; then
        (cd src && patch --batch --fuzz=0 -p1 < "$here/$trial.patch")
    fi
    build_consumer pbrs-codec-proof . "$name"
    cp segments.rs "$consumer/src/bin/segments.rs"
    build_consumer segments segments "$name"
    mv "$consumer/src/bin/segments.rs" "$name.segments.rs"
done
(cd segments && python3 -B "$here/segments.py" paired.csv --capture "$trial")
python3 -B "$wide/measure_reads.py" paired.csv --capture "$trial"
python3 -B "$wide/measure_reads.py" long.csv --long --capture "$trial"
(cd segments && python3 -B "$here/segments.py" long.csv --long --capture "$trial")
