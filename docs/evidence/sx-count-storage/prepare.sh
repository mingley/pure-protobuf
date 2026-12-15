#!/usr/bin/env bash
# Extend the PK-33h generated consumer without editing its sources.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source_dir="$(git rev-parse --show-toplevel)/docs/evidence"
out=${1:?supply an empty scratch directory}
bash "$source_dir/sx-record-decode/prepare.sh" "$out"
mv "$out/probe.rs" "$out/decode.rs"
{
    echo '#[allow(dead_code)] mod study { use super::*;'
    cat "$out/decode.rs"
    sed -n '/^fn edit_pbrs/,/^#\[inline(never)\]/{ /^#\[inline(never)\]/!p; }' \
        "$source_dir/sx-record-counts/probe.rs"
    cat "$here/counts.rs"
    echo '} fn main() { study::run() }'
} > "$out/probe.rs"
sed -i 's/sx_large_decode::record_window/sx_large_decode::study::record_window/' "$out/flame.py"
