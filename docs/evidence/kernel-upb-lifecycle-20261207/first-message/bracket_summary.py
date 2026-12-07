import csv
from math import sqrt
from pathlib import Path
from statistics import median
import sys

stages = ["arena_only", "new_empty", "new_scalars", "parse_full", "parse_node2", "parse_node4",
          "parse_node8", "fuse_node2", "fuse_node8"]
iterations = [250000, 250000, 200000, 80000, 50000, 28000, 14000, 40000, 8000]
data = {}
with Path(sys.argv[1]).open() as f:
    for row in csv.DictReader(f):
        i, slot, pos, n, sample = (int(row[key]) for key in ["block", "slot", "position", "iterations", "cpu_ns"])
        order = ["upb", "baseline1", "candidate", "baseline2"]
        if i % 2:
            order.reverse()
        stage, backend = row["stage"], row["backend"]
        assert i in range(16) and slot in range(4) and pos in range(9)
        assert int(row["alias"]) == (slot + i//2) % 4 and order[slot] == backend
        assert stage == stages[(pos+i) % 9] and n == iterations[stages.index(stage)] and sample > 0
        assert (i, stage, backend) not in data
        data[i, stage, backend] = sample/n
assert len(data) == 16*9*4
print("stage med_baseline_ns candidate_ns upb_ns delta_pct_both first_half second_half candidate_wins candidate/upb A2/A1_pct A/A_abs_pct")
for stage in stages:
    values = [[data[i,stage,backend] for i in range(16)] for backend in ["baseline1","baseline2","candidate","upb"]]
    a1, a2, cand, upb = values
    base = [sqrt(x*y) for x,y in zip(a1,a2)]
    relative = [100*(y/x-1) for x,y in zip(base,cand)]
    aa = [100*(y/x-1) for x,y in zip(a1,a2)]
    vs_c = median(y/z for y,z in zip(cand,upb))
    print(f"{stage:12s} {median(base):7.2f} {median(cand):7.2f} {median(upb):7.2f} "
          f"{median(relative):+6.2f} {median(relative[:8]):+6.2f} {median(relative[8:]):+6.2f} "
          f"{sum(p<0 for p in relative):2d}/16 {vs_c:5.3f} {median(aa):+6.2f} {median(abs(p) for p in aa):5.2f}")
