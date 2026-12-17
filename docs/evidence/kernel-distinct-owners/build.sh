#!/usr/bin/env bash
# Reuse the byte-only lane of the pinned Google Rust / direct C comparison.
set -euo pipefail
out=${1:?give a fresh absolute build directory}
rev=11a7f18f97a633990d406f4cf8ec8de36ba7cad2
driver=docs/evidence/kernel-byte-payloads
git show "$rev:$driver/build.sh" |
    sed -e "s/^before=.*/before=$rev/" \
        -e "s|^here=.*|here=\$PWD/$driver|" \
        -e 's/^for role in base fast;/for role in base;/' \
        -e 's/for suite in bytes numeric;/for suite in bytes;/' \
        -e '/python3 -B "\$out\/profile.py"/d' \
        -e '/^python3 -B "\$here\/controls.py"/,$d' |
    bash -s -- "$out" clone
# The extra-input validator checks two Rust arms. Both use the same executable.
ln -s base "$out/bytes/fast"
python3 -B "$driver/controls.py" prepare "$out/bytes" "$out/extras" --fields 14
(cd "$out" && sha256sum peer bytes/desc bytes/base/{count,time,heap} > pins.sha256)
