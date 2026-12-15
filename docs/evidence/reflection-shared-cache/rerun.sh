#!/usr/bin/env bash
# Rebuild both commits and the separate peer on Linux. Use a new directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../reflection-empty-read"
base=89e9463ff207c9ec74c45390bc21efb2e983d3df
updated=073a4bf78f454c21030542be32f69e603b0112d9
mkdir -- "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
out=$(cd "$1" && pwd)
bash "$here/build.sh" "$out/mixed" "$base"
bash "$here/build.sh" "$out/mixed" "$updated" peer
python3 -B "$here/results.py" --capture "$out/mixed"

# Reuse the complete 17-input study, including its locked consumer,
# 80 setup controls and 32 pool controls. Adapt the pins, check the two
# changed runtime files and apply the cache study’s thresholds.
export prior here
sed -e 's/^study=.*/study="$prior"/' \
    -e "s/^start=.*/start=$base/" -e "s/^updated=.*/updated=$updated/" \
    -e "s@':!src/dynamic.rs'@':!src/dynamic.rs' ':!src/table.rs'@" \
    -e 's@archive "$updated" src/dynamic.rs@archive "$updated" src/dynamic.rs src/table.rs@' \
    -e 's@^touch probe/pbrs-0.2.4/src/dynamic.rs@touch probe/pbrs-0.2.4/src/{dynamic,table}.rs@' \
    -e 's@^python3 -B "$study/results.py" --capture@python3 -B "$here/results.py" --controls@' \
    "$prior/rerun.sh" > "$out/controls.sh"
taskset -c 4 bash "$out/controls.sh" "$out/controls"
taskset -c 3 python3 -B "$prior/repeat.py" --capture "$out/controls/run"
