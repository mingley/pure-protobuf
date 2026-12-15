#!/usr/bin/env bash
# Reuse the previous comparison's fixture checks, build and measuring code.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$PWD/docs/evidence/sx-record-counts"
out=${1:?pass a temporary output directory}
mkdir -p "$out"
cp "$prior/build.sh" "$out/"
sed '/^fn main()/,$d' "$prior/probe.rs" >"$out/probe.rs"
cat "$here/forward.rs" >>"$out/probe.rs"
modes='("parse", "first", "again", "forward", "read", "edit", "shared-first", "shared-again", "shared-forward", "shared-read", "shared-edit", "long", "numbers", "small")'
sed "s/^MODES = .*/MODES = $modes/" "$prior/measure.py" >"$out/measure.py"
sed "s/^modes = .*/modes = $modes/" "$prior/report.py" >"$out/report.py"
sed 's/first read of all counts in a parsed SX Large/first encode of a parsed SX Large/' "$prior/flame.py" >"$out/flame.py"
mkdir -p "$out/signed"
sed -e 's/^import json, sys$/import json, sys, os/' \
    -e 's/str(Path.cwd())/os.environ["SIGNED_SOURCE"]/' "$prior/build.sh" >"$out/signed/build.sh"
sed '/^fn main()/,$d' "$prior/probe.rs" >"$out/signed/probe.rs"
cat "$here/signed.rs" >>"$out/signed/probe.rs"
sed 's/^MODES = .*/MODES = ("first", "again", "shared-first", "shared-again")/' \
    "$prior/measure.py" >"$out/signed/measure.py"
