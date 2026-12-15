#!/usr/bin/env bash
# Keep the generated messages, allocator, preparation boundary and timing
# order from the earlier SX studies. Give each operation mutable setup state.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?pass an absolute scratch directory}
src="$PWD/docs/evidence/sx-record-counts"
mkdir -p "$out"
cp "$src/build.sh" "$out"
sed -e '/^fn main()/,$d' -e 's/FnMut(\&T)/FnMut(\&mut T)/' \
    -e 's/let prepared =/let mut prepared =/' \
    -e 's/black_box(\&prepared)/black_box(\&mut prepared)/' "$src/probe.rs" > "$out/probe.rs"
cat "$here/edit.rs" >> "$out/probe.rs"
modes='("parse", "read", "append", "write", "rewrite", "edit", "first", "again", "forward", "shared-parse", "shared-read", "shared-append", "shared-write", "shared-rewrite", "shared-edit", "shared-first", "shared-again", "shared-forward", "mixed", "long", "singles", "signed", "prefilled")'
sed "s/^MODES = .*/MODES = $modes/" "$src/measure.py" > "$out/measure.py"
sed "s/^modes = .*/modes = $modes/" "$src/report.py" > "$out/report.py"
sed 's/first read of all counts in a parsed SX Large/first write of an edited SX Large/' "$src/flame.py" > "$out/flame.py"
