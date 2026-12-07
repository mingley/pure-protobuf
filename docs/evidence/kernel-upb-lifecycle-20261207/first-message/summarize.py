import csv
from pathlib import Path
from statistics import median
import sys

stages = ["arena_only", "new_empty", "new_scalars", "parse_full", "parse_node2", "parse_node4",
          "parse_node8", "fuse_node2", "fuse_node8"]
pinned_iterations = [250000, 250000, 200000, 80000, 50000, 28000, 14000, 40000, 8000]
backends = ["baseline", "candidate", "upb"]
times = {}
positions = {}
with Path(sys.argv[1]).open() as f:
    for row in csv.DictReader(f):
        pair, slot, position = (int(row[name]) for name in ("pair", "slot", "position"))
        n, sample = int(row["iterations"]), int(row["cpu_ns"])
        stage, backend = row["stage"], row["backend"]
        assert pair in range(8) and slot in range(3) and position in range(9)
        assert stage == stages[(position + pair) % 9] and n == pinned_iterations[stages.index(stage)]
        assert backend in backends and (pair, backend, stage) not in times and sample > 0
        assert positions.setdefault((pair, backend), slot) == slot
        times[pair, backend, stage] = sample / n
assert len(times) == 8 * 3 * 9
for i in range(8):
    assert positions[i, "upb"] == 1
    assert positions[i, "baseline"] != positions[i, "candidate"]
    if i:
        assert positions[i, "baseline"] != positions[i-1, "baseline"]
print("stage baseline_ns candidate_ns upb_ns paired_change_pct candidate_wins candidate_upb")
for stage in stages:
    b, c, u = ([times[i, backend, stage] for i in range(8)] for backend in backends)
    change = median(100*(y/x-1) for x, y in zip(b, c))
    vs_upb = median(y/z for y, z in zip(c, u))
    print(f"{stage:12s} {median(b):7.2f} {median(c):7.2f} {median(u):7.2f} {change:+6.2f} {sum(y<x for x,y in zip(b,c))}/8 {vs_upb:.3f}")

def counts(path):
    values = {}
    with Path(path).open() as f:
        for row in csv.DictReader(f):
            n = int(row["iterations"])
            assert n in (256, 512)
            nums = [int(row[name]) for name in ["requests", "requested_bytes", "free_calls"]]
            assert all(num % n == 0 for num in nums)
            values[row["stage"], row["implementation"], n] = tuple(num//n for num in nums)
    assert len(values) == 2*2*len(stages)
    for stage in stages:
        for backend in ["rust", "c"]:
            assert values[stage, backend, 256] == values[stage, backend, 512]
    return {(s, b): values[s, b, 256] for s in stages for b in ["rust", "c"]}

b, c = counts(sys.argv[2]), counts(sys.argv[3])
print("stage baseline(requests/bytes/frees) candidate upb")
for stage in stages:
    assert b[stage, "c"] == c[stage, "c"]
    records = (b[stage, "rust"], c[stage, "rust"], b[stage, "c"])
    print(stage, *("/".join(map(str, r)) for r in records))
