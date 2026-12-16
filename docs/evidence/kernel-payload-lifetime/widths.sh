#!/usr/bin/env bash
# Validate longer wire inputs with larger driver buffers. Never time this binary.
set -euo pipefail
d=${1:?path to first/clone}
here=$(cd "$(dirname "$0")" && pwd)
ukx=docs/evidence/kernel-byte-payloads
sed 's/\[32768\]/[1048576]/g' docs/evidence/kernel-packed/upb-write/peer.c > "$d/peer.c"
sed 's/\[32768\]/[1048576]/g' "$ukx/copy.c" > "$d/wide.c"
gcc -std=c11 -O3 -I"$d" -I"$UPB_INCLUDE" -I"$UPB_INCLUDE/third_party/utf8_range" "$d/wide.c" "$UPB_LIBRARY" -lm -o "$d/wide"
python3 -B "$here/widths.py" capture "$d"
