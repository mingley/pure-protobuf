#!/usr/bin/env bash
# Install only in a scratch archive. The project checkout remains unchanged.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "${1:?scratch tree}" && pwd)
test ! -e "$src/.git"
file="$src/bench/sx/client/src/bin/unpolled.rs"
test ! -e "$file"
mkdir -p "$(dirname "$file")"
{
    sed -n '/^mod count {/,/^static ALLOC: count::Alloc/p' \
        "$src/tests/proof/codec_benchmark/src/main.rs" | sed '/^#\[cfg(feature = "allocations")\]/d'
    cat "$here/unpolled.rs"
} > "$file"
