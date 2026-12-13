#!/usr/bin/env bash
# Assemble the same standalone consumer in a fresh directory. No working tree edits.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
base=79fc7ffc1d30c18f5161853bd28da4764a9a3469
trial=6f5a34b28d7234afbea15b4a847485943bc63fd0
consumer=src/tests/proof/codec_benchmark
case "$1" in
    base)
        mkdir src
        git -C "$repo" archive "$base" Cargo.toml Cargo.lock README.md build.rs src proto vendor \
            tests/proof/codec_benchmark | tar -x -C src
        mkdir -p "$consumer/src/bin"
        cp "$here/../packed-construction-20261211/validate.rs" validate.rs
        for study in packed-decode-20261211 packed-boundaries-20261211 packed-wide-reads-20261211; do
            patch --batch --fuzz=0 -p1 < "$here/../$study/inputs.patch"
        done
        {
            sed '/^fn sum(/,$d' "$consumer/src/main.rs"
            sed -n '/^\/\/ One indirect/,/^fn main()/p' "$here/../packed-construction-20261211/packed.rs" | sed '$d'
            sed '/^fn main()/,$d' validate.rs
            sed '/^fn main()/,$d' "$here/../packed-segments-20261212/segments.rs"
            sed -n '/^fn run(/,/^fn main()/p' "$here/../packed-runs-20261213/groups.rs" | sed '$d'
            cat "$here/ownership.rs"
        } > "$consumer/src/bin/ownership.rs" ;;
    trial)
        git -C "$repo" archive "$trial" src/packed.rs | tar -x -C src ;;
    *) exit 2 ;;
esac
sha256sum --check "$here/sources.sha256"
