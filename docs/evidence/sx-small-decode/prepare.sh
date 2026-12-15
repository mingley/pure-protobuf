#!/usr/bin/env bash
# Reuse the isolated adapter build, allocator, CPU timer and batch sampler.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src=$(git rev-parse --show-toplevel)/docs/evidence/sx-record-counts
out=${1:?pass a scratch directory}
mkdir -p "$out"
cp "$src/build.sh" "$out/build.sh"
{
    sed -n '/^#\[inline(never)\]/,/^fn main()/{ /^fn main()/!p; }' "$src/probe.rs"
    cat "$here/small.rs"
} > "$out/probe.rs"
sed -e 's/first read of all counts in a parsed SX Large/SX Small decode and drop/' \
    -e 's/8 fresh messages/8 batches of 256/' "$src/flame.py" > "$out/flame.py"
