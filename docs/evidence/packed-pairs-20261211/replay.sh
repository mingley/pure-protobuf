#!/usr/bin/env bash
# Rebuild a pair from the pinned checkout and measure owned generated consumers.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
proof="$here/../packed-construction-20261211"
prev="$here/../packed-decode-20261211"
base=b380fa698de7b4bf8dd2ddfcd10ba9f2673f5c63
trial=${1:?select an archived patch}
case "$trial" in
    adjacent|shared|slice|cursor) ;;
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
        cat "$here/negative.rs"
    } > "$consumer/src/bin/negative.rs"
    echo "5c09d454d604d48f2c2615423ff2bfe8ca71d97ec916597bb3ba7f175f84bbf4  $consumer/src/bin/negative.rs" | sha256sum --check -
    cargo build --release --locked --manifest-path "$consumer/Cargo.toml" --bin negative
    cp "$CARGO_TARGET_DIR/release/negative" "$name.negative"
    mv "$consumer/src/bin/negative.rs" "$name.negative.rs"
done
python3 -B "$wide/measure_reads.py" paired.csv --capture "$trial"
python3 -B "$wide/measure_reads.py" duration.csv --long --capture "$trial"
python3 -B "$here/negative.py" negative.csv --capture "$trial"
python3 -B "$wide/measure_reads.py" repeat.csv --long --capture "$trial"
python3 -B "$here/sizes.py" sizes.csv --capture "$trial"
