#!/usr/bin/env bash
# Rebuild one pair from the exact consumer lockfile in a fresh directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
rev=affbf1d6c2405967684b43635f39406b3a1ecdd8
trial=${1:?choose inline, owned, take, mask, bounds or ten}
case "$trial" in
    inline|owned|take) suite=setter ;;
    mask|bounds|ten) suite=validation ;;
    *) echo "unknown trial" >&2; exit 2 ;;
esac
mkdir -- "${2:?pass an unused output directory}"
cd "$2"
mkdir src
git -C "$repo" archive "$rev" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
    tests/proof/codec_benchmark | tar -x -C src
proof=src/tests/proof/codec_benchmark
entry="$proof/src/main.rs"
mv "$entry" main.rs.orig
{
    sed '/^fn sum(/,$d' main.rs.orig
    if [[ $suite = setter ]]; then
        cat "$here/packed.rs"
    else
        sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/packed.rs" | sed '$d'
        cat "$here/validate.rs"
    fi
} > "$entry"
sha256sum "$entry"
export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target"
for variant in base "$trial"; do
    if [[ "$variant" != base ]]; then
        (cd src && patch --batch --fuzz=0 -p1 < "$here/trials/$trial.patch")
    fi
    for mode in time alloc; do
        args=()
        if [[ $mode == alloc ]]; then args+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$proof/Cargo.toml" "${args[@]}"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$variant.$mode"
    done
done
python3 -B "$here/measure.py" "$trial" --capture results.csv
case "$trial" in
    owned|take|bounds|ten) python3 -B "$here/measure.py" "$trial" --long --capture duration.csv ;;
esac
if [[ $trial == ten ]]; then
    python3 -B "$here/measure.py" ten --controls --capture controls.csv
fi
