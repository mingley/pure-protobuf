#!/usr/bin/env bash
# Rebuild a pair from the pinned checkout and measure owned generated consumers.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
pairs="$here/../packed-pairs-20261211"
base=6e35505f08495239992eeb667d3cb92ecef12630
trial=${1:?select an archived patch}
case "$trial" in
    count|spare|capacity|direct) ;;
    *) echo "unknown trial" >&2; exit 2 ;;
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
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target"
for name in base "$trial"; do
    if [[ $name != base ]]; then
        (cd src && patch --batch --fuzz=0 -p1 < "$here/$trial.patch")
    fi
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$consumer/Cargo.toml" "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$name.$mode"
    done
    mkdir -p "$consumer/src/bin"
    {
        sed '/^fn main()/,$d' "$consumer/src/main.rs"
        cat "$pairs/negative.rs"
    } > "$consumer/src/bin/negative.rs"
    echo "5c09d454d604d48f2c2615423ff2bfe8ca71d97ec916597bb3ba7f175f84bbf4  $consumer/src/bin/negative.rs" | sha256sum --check -
    cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin negative
    cp "$CARGO_TARGET_DIR/release/negative" "$name.negative"
    mv "$consumer/src/bin/negative.rs" "$name.negative.rs"
    mkdir -p shapes
    file="$consumer/src/bin/shapes.rs"
    patch --batch --fuzz=0 -o "$file" "$consumer/src/main.rs" < "$here/shapes.patch"
    echo "8a886647b09476225efe3e5028920e74315d7cc6b6578c31d8a641d4b05a673b  $file" | sha256sum --check -
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin shapes "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/shapes" "shapes/$name.$mode"
    done
    mv "$file" "$name.shapes.rs"
    mkdir -p append
    file="$consumer/src/bin/append.rs"
    {
        sed '/^fn main()/,$d' "$name.shapes.rs"
        cat "$here/append.rs"
    } > "$file"
    echo "c549d2a9717d0ee4e1c9baf966b0f3e66a799e4fcee6271ff4b1f531accd6c33  $file" | sha256sum --check -
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin append "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/append" "append/$name.$mode"
    done
    mv "$file" "$name.append.rs"
done
python3 -B "$wide/measure_reads.py" paired.csv --capture "$trial"
python3 -B "$wide/measure_reads.py" duration.csv --long --capture "$trial"
python3 -B "$pairs/negative.py" negative.csv --capture "$trial"
python3 -B "$pairs/sizes.py" sizes.csv --capture "$trial"
(cd shapes && python3 -B "$here/shapes.py" shapes.csv --capture "$trial")

(cd append && python3 -B "$here/shapes.py" --append append.csv --capture "$trial")
(cd shapes && python3 -B "$here/shapes.py" --controls controls.csv --capture "$trial")
python3 -B "$here/shapes.py" --boundary boundary.csv --capture "$trial"
