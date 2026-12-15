#!/usr/bin/env bash
# Use the SX driver, allocation counters, sampler and validation from PK-33d.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass a temporary directory}
bash "$(git rev-parse --show-toplevel)/docs/evidence/sx-small-decode/prepare.sh" "$out"
sed -i 's/8 batches of 256/8 batches of 128/' "$out/flame.py"
sed -i '/^fn main()/,$d' "$out/probe.rs"
cat "$here/strings.rs" >> "$out/probe.rs"
