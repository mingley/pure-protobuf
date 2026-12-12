#!/usr/bin/env bash
# Inspect saved data by default. A fresh run requires a new directory.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
if [[ $# == 0 ]]; then
    python3 -B "$study/report.py" "$study/baseline.json" --baseline
    for file in samples heap; do
        echo "$file"
        python3 -B "$study/report.py" "$study/$file.json"
    done
    exit 0
fi
if [[ $# != 1 ]]; then echo 'usage: bash replay.sh [NEW_DIRECTORY]' >&2; exit 2; fi
repo=$(git -C "$study" rev-parse --show-toplevel)
rev=6092560dd1d8447cf87ff486e837b24909fdf843
evidence="$study/.."
here="$evidence/packed-fixed-20261212"
git -C "$repo" diff --quiet "$rev" -- docs/evidence/packed-fixed-20261212/{fixed.rs,replay.sh} \
    docs/evidence/packed-conversion-20261212/flame.py docs/evidence/packed-empty-20261212/guard.patch \
    docs/evidence/packed-direct-20261212/direct.patch
if [[ -n ${GLIBC_TUNABLES:-} ]]; then echo "unset GLIBC_TUNABLES" >&2; exit 1; fi
[[ $(getconf GNU_LIBC_VERSION) == glibc* ]]
test "$(protoc --version)" = "libprotoc 35.1"
mkdir -- "$1"
cd -- "$1"

# Reuse the pinned Prost bindings and verify the lockfile and schema.
source <(sed -n '/^mkdir base$/,/^} > .*src\/main.rs"/p' "$here/replay.sh")
{
    sed -n '/^#\[cfg(feature = "allocations")\]/,/^fn sum(/{ /^fn sum(/d; p; }' original.rs
    sed '/^fn run<M>(/,$d' "$here/fixed.rs"
    cat "$study/size.rs"
} > "$crate/src/main.rs"

for version in base trial; do
    if [[ $version == trial ]]; then
        # Reproduce the combined PK-14d experiment in the throwaway export.
        patch --batch --no-backup-if-mismatch --fuzz=0 -d base -p1 < "$evidence/packed-empty-20261212/guard.patch"
        patch --batch --no-backup-if-mismatch --fuzz=0 -d base -p1 < "$evidence/packed-direct-20261212/direct.patch"
    fi
    for mode in cpu alloc; do
        flags=()
        if [[ $mode == alloc ]]; then flags+=(--features allocations); fi
        cargo build --release --locked --manifest-path "$crate/Cargo.toml" "${flags[@]}"
        cp "$CARGO_TARGET_DIR/release/pbrs-codec-proof" "$version.$mode"
        "./$version.$mode" check
    done
    source <(sed -n '/^proto=google/,/^protoc .*--decode=/p' "$here/replay.sh")
    if [[ $version == base ]]; then
        python3 -B "$study/report.py" baseline.json --capture --baseline
    fi
    valgrind --quiet --tool=callgrind --compress-pos=no --compress-strings=no \
        --separate-callers=12 --callgrind-out-file="$version.cg" \
        "./$version.cpu" pbrs built reuse size 4096 3 > "$version-profile"
    python3 -B "$evidence/packed-conversion-20261212/flame.py" "$version.cg"
    sed -i 's/fresh packed setter and first write, 16 words, reused output, 4096 iterations/setter, sizing and eight writes, 4096 words, reused output, 3 iterations/' "$version.svg"
    grep -q 'sizing and eight writes' "$version.svg"
done
python3 -B "$study/report.py" samples.json --capture
GLIBC_TUNABLES=glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432 \
    python3 -B "$study/report.py" heap.json --capture
