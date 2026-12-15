#!/usr/bin/env bash
# Rebuild both commits and all three readers on Linux. Use a new directory.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../reflection-empty-read"
base=ac45cd913d978b866dd717feec9c18e589d899d8
updated=f8794cafea8f8ce538c258ef7d8c3495e065997c
mkdir -- "${1:?usage: bash rerun.sh NEW_DIRECTORY}"
out=$(cd "$1" && pwd)
for pin in "$base" "$updated"; do
    bash "$here/build.sh" "$out/mixed" "$pin"
done
python3 -B "$here/results.py" --capture "$out/mixed"

# Reuse the complete 17-input study, including its locked consumer,
# 80 setup controls and 32 pool controls. Only the pins and the second
# changed runtime file differ from its original source selection.
export prior
sed -e 's/^study=.*/study="$prior"/' \
    -e "s/^start=.*/start=$base/" -e "s/^updated=.*/updated=$updated/" \
    -e "s@':!src/dynamic.rs'@':!src/dynamic.rs' ':!src/table.rs'@" \
    -e 's@archive "$updated" src/dynamic.rs@archive "$updated" src/dynamic.rs src/table.rs@' \
    -e 's@^touch probe/pbrs-0.2.4/src/dynamic.rs@touch probe/pbrs-0.2.4/src/{dynamic,table}.rs@' \
    "$prior/rerun.sh" > "$out/controls.sh"
taskset -c 4 bash "$out/controls.sh" "$out/controls"
taskset -c 3 python3 -B "$prior/repeat.py" --capture "$out/controls/run"
