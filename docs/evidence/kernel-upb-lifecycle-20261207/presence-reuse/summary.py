"""Recompute the captured ratios from the original paired process samples."""
import csv
import gzip
from collections import defaultdict
from pathlib import Path
from statistics import median

here=Path(__file__).resolve().parent
groups=defaultdict(lambda:defaultdict(dict))
with gzip.open(here/"cpu.csv.gz","rt") as stream:
    for r in csv.DictReader(stream):
        groups[r["capture"],r["shape"]][int(r["block"])][r["arm"]]=r
counts=defaultdict(set)
with gzip.open(here/"alloc.csv.gz","rt") as stream:
    for r in csv.DictReader(stream):
        n=int(r["n"])
        counts[r["shape"],r["arm"]].add(tuple(int(r[key])//n for key in ("requests","bytes")))
for key,pairs in groups.items():
    assert set(pairs)==set(range(12))
    values=defaultdict(list)
    for arms in pairs.values():
        assert len({r["digest"] for r in arms.values()})==1
        for arm,r in arms.items():
            values[arm].append(int(r["cpu_ns"])/int(r["n"]))
    ratios=[x/y for x,y in zip(values["stock"],values["candidate"])]
    print(*key,*(f"{median(values[a]):.2f}" for a in ("stock","candidate","upb") if a in values),
          f"{median(ratios):.3f}",f"{sum(x>1 for x in ratios)}/12",
          *(next(iter(counts[key[1],a])) for a in ("stock","candidate","upb") if a in values))
assert all(len(c)==1 for c in counts.values())
