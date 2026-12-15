#!/usr/bin/env bash
# Run at the repository root. Replay requires Python and standard shell tools.
set -euo pipefail
study=$(cd "$(dirname "$0")" && pwd)
samples=${1:-$study}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bash docs/evidence/sx-record-edit/prepare.sh "$work"
python3 -B "$study/compare.py" "$samples"
for grid in times cpu1; do
    echo "15-byte cache, $grid"
    python3 -B "$work/report.py" "$samples" --times "$grid.jsonl"
done
echo '15-byte cache with forced inlining, CPU 2'
cp "$samples"/{base.json,prost.json,inline15.jsonl} "$work/"
cp "$samples/inline15.json" "$work/trial.json"
python3 -B "$work/report.py" "$work" --times inline15.jsonl
for order in sx-codec prost-first; do
    echo "15-byte cache, $order"
    python3 -B bench/sx/report.py "$samples/$order.jsonl"
done
