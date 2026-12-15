#!/usr/bin/env bash
# Extend PK-33j in scratch. Both revisions use this exact consumer.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass an empty scratch directory}
bash "$(git rev-parse --show-toplevel)/docs/evidence/sx-count-storage/prepare.sh" "$out"
sed -i -e 's/^fn input_for(/fn earlier_input(/' -e '$d' "$out/probe.rs"
cat "$here/first.rs" >> "$out/probe.rs"
echo '} fn main() { study::dispatch() }' >> "$out/probe.rs"
