#!/bin/bash
# Run from the patched checkout. Use distinct output directories for new captures.
set -euo pipefail
out="$(cd "$(dirname "$0")" && pwd)"
probe=${1:?diagnostic rpc-bench}
fixed=${2:?fixed copy client}
whole=${3:?whole-write server}
capture=${4:-$out/capture}
lock=${BENCH_LOCK:-$out/bench.lock}
mkdir "$capture"
sha256sum "$probe" "$fixed" "$whole" > "$capture/binaries.sha256"
git rev-parse HEAD > "$capture/sha"
cpus=(1,2 3,4)
for pattern in zero noise
do
    extra=()
    if [[ "$pattern" == noise ]]; then extra+=(--noise); fi
    (
        flock 9
        date -u
        if [[ -f /sys/fs/cgroup/cpu.stat ]]; then cat /sys/fs/cgroup/cpu.stat; fi
        set -x
        PBRS_REJOIN_COUNTS=1 python3 -B bench/rpc.py "$probe" "$capture/$pattern" \
            --before "$whole" --copy-client "$fixed" --replies 64 --bytes 131072 \
            --in-flight 4 --connections 1 --workers 2 --calls 36 --blocks 6 \
            --cpus "${cpus[@]}" --first-response "${extra[@]}" || exit $?
        set +x
        if [[ -f /sys/fs/cgroup/cpu.stat ]]; then cat /sys/fs/cgroup/cpu.stat; fi
        date -u
    ) 9>"$lock" > "$capture/$pattern.log" 2>&1 || { tail -25 "$capture/$pattern.log"; exit 1; }
    cat "$capture/$pattern.log"
done
python3 -B "$out/analyze.py" "$capture" | tee "$capture/summary.txt"
