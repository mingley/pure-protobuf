"""Summarize paired process CPU and check raw digest and allocation agreement."""
from collections import defaultdict
import csv
import gzip
from pathlib import Path
from statistics import median

here = Path(__file__).resolve().parent
groups = defaultdict(lambda: defaultdict(dict))
with gzip.open(here/"cpu.csv.gz", "rt") as stream:
    for r in csv.DictReader(stream):
        key = tuple(r[k] for k in ("study","repeat","link","shape"))
        block = groups[key][int(r["block"])]
        assert r["arm"] not in block
        block[r["arm"]] = r
for key, blocks in groups.items():
    assert set(blocks) == set(range(64 if key[0] == "cold" else 12))
    values = defaultdict(list)
    for block in blocks.values():
        assert len({r["digest"] for r in block.values()}) == 1
        assert len({r["n"] for r in block.values()}) == 1
        for arm, r in block.items():
            values[arm].append(int(r["cpu_ns"])/int(r["n"]))
    ratios = [x/y for x,y in zip(values["stock"],values["candidate"])]
    costs = [f"{median(values[a]):.2f}" if a in values else "-" for a in ("stock","candidate","upb","cpp")]
    print(*key, *costs, f"{median(ratios):.3f}", f"{sum(q>1 for q in ratios)}/{len(ratios)}")
amounts=defaultdict(set)
with gzip.open(here/"alloc.csv.gz","rt") as stream:
    for r in csv.DictReader(stream):
        n=int(r["n"])
        amounts[r["shape"]].add(tuple(int(r[k])/n for k in ("requests","bytes")))
for shape, counts in amounts.items():
    assert len(counts)==1
    print("requests/bytes",shape,*next(iter(counts)))
