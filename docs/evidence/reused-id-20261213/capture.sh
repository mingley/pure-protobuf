#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
python3 -B "$here/check.py" --capture paired
taskset -c "${REPEAT_CPU:?}" python3 -B "$here/check.py" --capture long
(cd alternate && python3 -B "$here/check.py" --capture link)
mv alternate/link.{csv,json} alternate/link-tails.json.gz .
gzip -n -9 paired.csv long.csv link.csv
# Stop after each prefix of the shuffled cycle. The consumer checks the
# final bytes and value on exit, so this covers all intermediate results.
for exe in base.time trial.time alternate/base.time alternate/trial.time; do
    for peer in pbrs prost; do
        for n in {1..100}; do
            "./$exe" "$peer" vary 1 "$n" > /dev/null
        done
    done
done
