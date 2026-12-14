#!/usr/bin/env bash
# In the scratch directory prepared by build.sh, pass the same build label.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
for link in field mirror; do
    (cd "$1/$link" && python3 -B "$here/runs.py" --capture)
done
cd "$1/field"
sed -e 's/^for case in .*/for case in sharebytespairafter32 sharebytesshortafter32; do/' \
    -e 's/pbrs rpc/pbrs parse/' -e 's/warm map output/parse and drop generated batch/' \
    "$here/../string-map-output-20261214/stacks.sh" > stacks.sh
bash -c 'source stacks.sh' "$here/../string-map-output-20261214/stacks.sh"
