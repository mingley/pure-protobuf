"""Verify position, role, and pair counts. Paired median CPU ratios >1 favor the candidate."""
import csv
import gzip
import sys
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median

root, phase = Path(sys.argv[1]), sys.argv[2]
peers = ["before", "shipping", "base", "upb-fast"]
roles = [r.split()[1] for r in (root / (phase + ".sha256")).read_text().splitlines() if not r.endswith("-alloc")]
candidates = [r for r in roles if r not in peers]
if phase == "repeat":
    assert candidates == ["chosen", "empty-last", "inline-header"]
    peers.append("chosen")
batches = {}
cpu = defaultdict(lambda: defaultdict(dict))
orders = defaultdict(dict)
counts = defaultdict(dict)
def read_samples(name):
    path = root / name
    if path.is_file():
        return path.open()
    return gzip.open(str(path) + ".gz", "rt")
with read_samples(phase + ".csv") as rows:
    for r in csv.DictReader(rows):
        key = r["case"], r["operation"]
        role, block = r["role"], int(r["block"])
        order = r["order"].split("/")
        assert sorted(order) == sorted(roles) and role in order
        assert orders[key].setdefault(block, order) == order
        samples = cpu[key][role]
        assert block not in samples
        assert int(r["cpu_ns"]) > 0
        assert batches.setdefault(key, int(r["batch"])) == int(r["batch"])
        samples[block] = int(r["cpu_ns"]) / (256 * int(r["batch"]))
expected = dict(scan=22)
if phase != "screen":
    with read_samples("alloc.csv" if phase == "control" else "repeat-alloc.csv") as rows:
        for r in csv.DictReader(rows):
            key = r["case"], r["operation"]
            assert r["role"] not in counts[key]
            assert batches[key] == int(r["batch"])
            counts[key][r["role"]] = tuple(int(r[k]) for k in ("batch", "calls", "requested_bytes"))
    assert cpu.keys() == counts.keys()
    expected.update(parse=22, parse_scan=22, parse_edit=18, encode=22)
assert Counter(key[1] for key in cpu) == expected
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["candidate", "case", "operation", "candidate_ns"] + [r + "_ns" for r in peers]
                + [col for r in peers for col in (r + "_over_candidate", "wins_vs_" + r)]
                + ["shipping_over_before", "same_alloc"])
blocks = range(2 * len(roles))
for key, values in cpu.items():
    if counts:
        assert set(counts[key]) == set(roles)
    for role in roles:
        assert set(values[role]) == set(blocks)
        assert Counter(o.index(role) for o in orders[key].values()) == dict.fromkeys(range(len(roles)), 2)
    for order in orders[key].values():
        assert order[::-1] in orders[key].values()
    def ratios(a, b):
        return [values[a][i] / values[b][i] for i in blocks]
    for candidate in candidates:
        summary = []
        for role in peers:
            v = ratios(role, candidate)
            summary.extend([round(median(v), 5), sum(x > 1 for x in v)])
        writer.writerow([candidate, *key] + [round(median(values[r].values()), 3) for r in [candidate, *peers]] + summary
                        + [round(median(ratios("shipping", "before")), 5),
                           int(counts[key][candidate] == counts[key]["before"]) if counts else ""])
