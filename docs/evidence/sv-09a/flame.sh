#!/usr/bin/env bash
# Adapt only the root and presentation of the checked-in proof renderer.
set -euo pipefail
sed -e 's/codec_pbrs::record_window/prep_srv::serve/g' \
    -e 's/Callgrind Ir, first read of all counts in a parsed SX Large, /Streaming RPC native server, Callgrind Ir, /' \
    -e 's/8 fresh messages/8 warmups + 32 RPCs/' \
    -e 's/height="310"/height="752"/' -e 's/y = 308/y = 750/' \
    -e 's/if width > 0.5:/if width > 3:/' \
    "src/docs/evidence/sx-record-counts/flame.py" > renderer.py
for f in *.profile; do python3 renderer.py "$f"; done
