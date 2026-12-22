#!/usr/bin/env bash
# Run from a complete checkout and pass a new absolute directory on Linux.
set -euo pipefail
d=$(cd "$(dirname "$0")" && pwd)
out=${1:?fresh absolute directory}
[[ "$out" == /* && ! -e "$out" ]]
mkdir -p "$out"
exec 9>"${PBRS_BENCH_LOCK:-$out/bench.lock}"
flock -x 9
export RUST_TEST_THREADS=1 PBRS_VARINT_BULK_N=500000 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR="$out/target"
tested=$(head -n1 "$d/focused.txt")
git worktree add --detach "$out/checked" "$tested"
(
    cd "$out/checked"
    for profile in native features; do
        mapfile -t targets < <(awk -v p="$profile" -F, '$1==p && $2!="pbrs_grpc"{print "--test";print $2}' "$d/tests.csv")
        if [[ $profile == features ]]; then targets+=(--all-features); fi
        cargo test --locked -p pbrs-grpc --lib "${targets[@]}" -- --test-threads=1
    done
    cargo clippy --locked -p pbrs-grpc --all-features --lib --tests -- -D warnings
    cargo fmt --all -- --check
)
for arm in before after; do
    if [[ $arm == before ]]; then
        rev=0d670ef50eb1589a3d7be159a4a3e386ae91c20a
    else
        rev=e12985b2c8cb909c4e9c0b6922940e827c5e3069
    fi
    git worktree add --detach "$out/$arm" "$rev"
    (
        cd "$out/$arm"
        gzip -dc "$d/allocations.patch.gz" | git apply
        cargo test --locked -p pbrs-grpc --features grpc-web --lib \
            trailer_frame_allocation_probe -- --nocapture --test-threads=1 2>&1 | tee "$out/$arm.log"
    )
done
python3 -B - "$out" "$d/allocations.csv" <<'PY'
import csv, re, sys
from pathlib import Path
out, comparisons = map(Path, sys.argv[1:])
for arm, prefix in (("before", "old"), ("after", "new")):
    rows = {}
    for line in (out / (arm + ".log")).read_text().splitlines():
        if "WEB_FRAME " in line:
            name, *fields = line.split("WEB_FRAME ")[1].split()
            rows[name] = [int(v.split("=")[1]) for v in fields]
    assert len(rows) == 15
    for row in csv.DictReader(comparisons.open()):
        ref = [int(row["frame_bytes"])] + [int(row[prefix + "_" + field]) for field in ("requests","realloc","bytes")]
        got = rows.pop(row["case"])
        assert ref[0] == got[0], (row["case"], ref, got)
        if ref != got:
            print(arm, row["case"], "recorded", ref, "local", got)
    assert not rows
PY
