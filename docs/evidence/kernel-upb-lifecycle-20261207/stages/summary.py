import csv
from pathlib import Path
from statistics import median
import sys

data = {}
cases = ["new_empty", "new_scalars", "parse_empty", "parse_id", "parse_ts", "parse_full"]
with Path(sys.argv[1]).open() as f:
    rows = list(csv.DictReader(f))
assert len(rows) == 96
for r in rows:
    p, i, slot, n, cpu = [int(r[k]) for k in ("pair", "position", "slot", "iterations", "cpu_ns")]
    case, impl = r["stage"], r["implementation"]
    stage = (p+i) % 6
    assert case == cases[stage] and impl == ("pbrs" if (p + stage + slot) % 2 == 0 else "upb")
    assert n == 200000 and cpu > 0 and (p, case, impl) not in data
    data[p, case, impl] = cpu / n
for case in cases:
    r,c = ([data[p,case,impl] for p in range(8)] for impl in ("pbrs","upb"))
    print(f"{case:12s} {median(r):7.2f} {median(c):7.2f}    {median([a-b for a,b in zip(r,c)]):7.2f}     {median([a/b for a,b in zip(r,c)]):6.3f}")
def gaps(case):
    return [data[p,case,'pbrs']-data[p,case,'upb'] for p in range(8)]
for a,b in [('new_scalars','new_empty'),('parse_empty','new_scalars'),('parse_full','parse_empty'),('parse_ts','parse_id')]:
    xs=[x-y for x,y in zip(gaps(a),gaps(b))]
    print(f"incremental gap {a}-{b}: {median(xs):.2f} ns; range [{min(xs):.2f}, {max(xs):.2f}]")
proportions=[a/b for a,b in zip(gaps('new_scalars'),gaps('parse_full'))]
print(f"median paired share of full gap present at new_scalars: {median(proportions):.3f}")
