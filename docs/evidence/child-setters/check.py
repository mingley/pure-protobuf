"""Check per-operation construction costs from a capture or the saved runs."""
import csv
import json
from pathlib import Path
from statistics import median
import sys

from capture import cases

if not __debug__:
    raise SystemExit("Run without -O or PYTHONOPTIMIZE")
directory = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
before, after = [json.loads((directory / f"{arm}-pbrs.json").read_text()) for arm in ("base", "new")]
assert before.keys() == after.keys() == cases.keys()
with (directory / "samples.csv").open() as source:
    rows = list(csv.DictReader(source))
assert len(rows) == 320


def values(case, mode, peer, arm, key):
    group = [r for r in rows if (r["case"], r["mode"], r["peer"], r["variant"]) == (case, mode, peer, arm)]
    assert [int(r["block"]) for r in group] == list(range(8 if mode == "cpu" else 2))
    assert all(int(r["iters"]) == (cases[case] if mode == "cpu" else 2000) for r in group)
    return [int(r[key]) / int(r["iters"]) for r in group]


print("case          Ir base → new    CPU ns (base / new / Prost)    CPU change  wins  requests / bytes")
for case in cases:
    for row, arm in ((before[case], "base"), (after[case], "new")):
        assert row["case"] == case and row["peer"] == "pbrs" and row["arm"] == arm
        a, b = row["counts"]
        assert (b - a) / 1100 == row["instructions"] > 0
    old_ir, new_ir = before[case]["instructions"], after[case]["instructions"]
    limit = 0.98 if case in ("node4", "node8", "envelope") else 1.01
    assert new_ir <= old_ir * limit, f"{case} did not meet the instruction gate"
    base = values(case, "cpu", "pbrs", "base", "cpu_ns")
    new = values(case, "cpu", "pbrs", "new", "cpu_ns")
    peer = values(case, "cpu", "prost", "new", "cpu_ns")
    counts = []
    for key in ("calls", "bytes"):
        old, current = [values(case, "alloc", "pbrs", arm, key) for arm in ("base", "new")]
        assert old == current and len(set(old)) == 1
        counts.append(old[0])
    ratios = [y / x for x, y in zip(base, new)]
    print(f"{case:10} {old_ir:7.1f} → {new_ir:7.1f} "
          f"{median(base):8.2f} / {median(new):6.2f} / {median(peer):6.2f}   "
          f"{median(ratios)-1:+8.2%}    {sum(x < 1 for x in ratios)}/8    {counts[0]:g} / {counts[1]:g}")
