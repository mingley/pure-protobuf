"""Verify the stored dev-loop result and identify the allocation counterexamples."""
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

if len(sys.argv) > 2 or not __debug__:
    sys.exit("usage: python3 -B check.py [MEASUREMENT_DIRECTORY]")
folder = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent
sides = {"current", "growth", "direct", "peer"}
targets = {"several-15/fresh", "several-16/fresh"}


def read(name):
    return json.loads((folder / (name + ".json")).read_text())


def compare(label, suffix="", count=156):
    old, new = read("current" + suffix), read(label + suffix)
    assert len(old) == count and old.keys() == new.keys()
    slower, larger = [], []
    for case, (nbytes, ir, calls, requested) in old.items():
        n, cost, n_calls, n_requested = new[case]
        assert n == nbytes and ir > 0 and cost > 0
        if cost * 100 > ir * 101:
            slower.append(case)
        if n_calls > calls or n_requested > requested:
            larger.append(case)
    print(label + suffix, "of", count, "over 1% Ir", len(slower), "more calls/bytes", len(larger))
    return slower, larger


def slices(label):
    with (folder / (label + ".csv")).open() as stream:
        rows = {}
        for row in csv.DictReader(stream):
            key = row["case"] + "/" + row["operation"]
            assert key not in rows
            rows[key] = tuple(int(row[k]) for k in ("wire_bytes", "emit_calls", "emit_bytes"))
    assert len(rows) == 104
    return rows


for side in sorted(sides):
    expected = read(side)
    seen = set()
    for line in (folder / (side + ".trace")).read_text().splitlines():
        key, wire, counts = line.split(maxsplit=2)
        sizes = json.loads(counts)
        assert key.endswith("/fresh") and key not in seen
        seen.add(key)
        assert [int(wire), len(sizes), sum(sizes)] == [expected[key][i] for i in (0, 2, 3)]
        if key in targets or key == "child-words/fresh":
            print(side, key, sizes)
    assert len(seen) == 52

assert slices("current") == slices("growth") == slices("direct")
for side in ("growth", "joined", "look"):
    compare(side)
    compare(side, "-wide", 52)
compare("direct")
compare("growth", "-late")

data = read("orders")
assert set(data) == {"original", "late", "first-15", "first-16"}
for order, group in data.items():
    cases = targets if not order.startswith("first-") else {"several-" + order[-2:] + "/fresh"}
    assert group["costs"].keys() == cases
    for key, rows in group["costs"].items():
        assert rows.keys() == sides
        for side, (ir, req, size, alloc, other) in rows.items():
            assert ir == alloc + other
            assert [req, size] == read(side)[key][2:]
            if order in ("original", "late"):
                tag = "-late" if order == "late" else ""
                assert ir == read(side + tag)[key][1]
        print(order, key, "allocator / other Ir per write",
              {side: [round(n / 256) for n in row[3:]] for side, row in rows.items()})
        for debug in ("1", "0"):
            if order == "original":
                block = (folder / f"samples-{debug}.json.gz").read_bytes()
                rounds = json.loads(gzip.decompress(block))
                assert len(rounds) == 12
            else:
                rounds = group["times"][debug]
                assert len(rounds) == 4
                assert all(set(column) == sides for column in zip(*rounds, strict=True))
            for run in rounds:
                assert run.keys() == sides
                for side in sides:
                    n, count, cpu, elapsed, p50, p99 = run[side][key]
                    assert n == read(side)[key][0] and count == 3_000_000 // (n + 32)
                    assert min(cpu, elapsed) > 0 and 0 < p50 <= p99
            print("debug", debug, "CPU / elapsed / p50 / p99 relative to growth",
                  {side: [round(median(run[side][key][i] / run["growth"][key][i]
                                       for run in rounds), 3) for i in range(2, 6)]
                   for side in ("current", "peer")})

holdout = read("trailing")
assert len(holdout) == 8
lost = []
for name, rows in holdout.items():
    assert rows.keys() == sides and len({v[0] for v in rows.values()}) == 1
    if rows["growth"][2] > rows["current"][2]:
        lost.append(name)
        print("extra requested bytes", name, rows["growth"][2] - rows["current"][2])
print("More requested bytes in", len(lost), "of", len(holdout), "trailing-field controls")
