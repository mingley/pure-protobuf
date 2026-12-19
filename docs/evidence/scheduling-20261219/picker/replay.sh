#!/usr/bin/env bash
# From the repository root, use a free CPU. Supply the common lock if sharing a host.
set -euo pipefail
out=$(mktemp -d)
data=$(cd "$(dirname "$0")" && pwd)
lock=${PBRS_BENCH_LOCK:-$out/bench.lock}
cpu=${CORE:-3}
echo "Results in $out"
git worktree add --quiet --detach "$out/src" 7d65afde2f2a774a9d754d0404891ae4949841eb
cp "$data"/{fixture.rs,extract.py,report.py,small.py} "$out/"
cd "$out/src"
git apply "$data/picker.patch"
for mode in pilot final; do
    python3 -B "$out/extract.py" "$mode" > "$out/$mode.sha256"
    cmp "$data/$mode.sha256" "$out/$mode.sha256"
done
python3 -B "$out/small.py"
cd "$out"
for mode in pilot final small; do
    blocks=16
    work=3000000
    if [[ "$mode" = pilot ]]; then
        blocks=8
        work=1350000
    fi
    flock -s "$lock" rustc --edition 2024 -O --emit=asm,link --out-dir . "$mode.rs"
    flock "$lock" taskset -c "$cpu" "./$mode" verify > "$mode.verify"
    cmp "$data/$mode.verify" "$mode.verify"
    flock "$lock" taskset -c "$cpu" "./$mode" "$blocks" "$work" > "$mode.csv"
    python3 -B report.py "$mode" > "$mode-summary.txt"
done
