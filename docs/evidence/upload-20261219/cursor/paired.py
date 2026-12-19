"""Audit role balance and report paired ratios for every measured operation."""
import csv
import sys
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median

root = Path(sys.argv[1])
roles = ("before", "cursor", "shipping", "base", "upb-fast")
cpu = defaultdict(lambda: defaultdict(dict))
orders = defaultdict(dict)
counts = defaultdict(dict)
with (root / "raw.csv").open() as rows:
    for r in csv.DictReader(rows):
        key = r["case"], r["operation"]
        role, block = r["role"], int(r["block"])
        order = r["order"].split("/")
        assert sorted(order) == sorted(roles) and role in order
        assert orders[key].setdefault(block, order) == order
        samples = cpu[key][role]
        assert block not in samples
        samples[block] = int(r["cpu_ns"]) / (256 * int(r["batch"]))
with (root / "alloc.csv").open() as rows:
    for r in csv.DictReader(rows):
        key = r["case"], r["operation"]
        assert r["role"] not in counts[key]
        counts[key][r["role"]] = tuple(int(r[k]) for k in ("batch", "calls", "requested_bytes"))
assert len(cpu) == 106 and cpu.keys() == counts.keys()
assert Counter(key[1] for key in cpu) == dict(parse=22, scan=22, parse_scan=22, parse_edit=18, encode=22)
writer = csv.writer(sys.stdout, lineterminator="\n")
peers = [r for r in roles if r != "cursor"]
writer.writerow(["case", "operation"] + [r + "_ns" for r in roles]
                + [col for r in peers for col in (r + "_over_cursor", "wins_vs_" + r)]
                + ["shipping_over_before", "same_alloc"])
for key, values in cpu.items():
    assert set(counts[key]) == set(roles)
    for role in roles:
        assert set(values[role]) == set(range(10))
        assert Counter(o.index(role) for o in orders[key].values()) == dict.fromkeys(range(5), 2)
    for order in orders[key].values():
        assert order[::-1] in orders[key].values()
    def ratios(a, b):
        return [values[a][i] / values[b][i] for i in range(10)]
    summary = []
    for role in peers:
        v = ratios(role, "cursor")
        summary.extend([round(median(v), 5), sum(x > 1 for x in v)])
    writer.writerow([*key] + [round(median(values[r].values()), 3) for r in roles] + summary
                    + [round(median(ratios("shipping", "before")), 5),
                       int(counts[key]["cursor"] == counts[key]["before"])])
