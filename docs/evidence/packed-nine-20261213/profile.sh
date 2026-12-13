#!/usr/bin/env bash
# Run from controls/. Keep the earlier study's paired Callgrind windows.
set -euo pipefail
prior="$(cd "$(dirname "$0")/../packed-widths-20261213" && pwd)"
sed -e 's/readrange 256/readnine 256/' -e 's/one to ten bytes each/nine bytes each/' \
    -e "s/wide=inclusive('decode_wide_'))/wide_pair=inclusive('decode_wide_'), nine_run=inclusive('decode_nine_run'))/" \
    "$prior/profile.sh" > nine-profile.sh
bash -c 'source nine-profile.sh' "$prior/profile.sh" "$@"
