"""Check the recorded allocations and costs of both PK-18l experiments."""
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

if not __debug__ or len(sys.argv) > 2:
    sys.exit("usage: python3 -B check.py [RESULTS_DIRECTORY]")
folder = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent
sides = ("current", "pair", "direct", "peer")
targets = ("several-15/fresh", "several-16/fresh")


def read(name):
    return json.loads((folder / f"{name}.json").read_text())


def check_costs(suffix, count):
    baseline = read("current" + suffix)
    assert len(baseline) == count
    for side in ("pair", "direct"):
        data = read(side + suffix)
        assert data.keys() == baseline.keys()
        losses, more = {}, []
        for case, (size, ir, calls, requested) in baseline.items():
            wire, cost, n, total = data[case]
            assert wire == size and ir > 0 and cost > 0
            if suffix == "-late":
                # orders.py exchanges these fixtures in the same executable.
                tag, op = case.split("/")
                swapped = {"child-words": "control-2-2", "control-2-2": "child-words"}
                case = swapped.get(tag, tag) + "/" + op
            if cost * 100 > ir * 101:
                losses[case] = 100 * (cost / ir - 1)
            if n > calls or total > requested:
                more.append(case)
        print(f"{side + suffix:<13} {len(losses)}/{count} over 1% Ir, {len(more)} allocation losses")
        if losses:
            worst = max(losses, key=losses.get)
            print(f"  largest instruction increase {worst} +{losses[worst]:.2f}%")
        if more:
            print("  more calls or bytes", ", ".join(more))


def check_trace(side):
    data = read(side)
    seen = set()
    for line in (folder / f"{side}.trace").read_text().splitlines():
        key, wire, sizes = line.split(maxsplit=2)
        requests = json.loads(sizes)
        assert key.endswith("/fresh") and key not in seen
        seen.add(key)
        assert [int(wire), len(requests), sum(requests)] == [data[key][i] for i in (0, 2, 3)]
        if key in targets:
            assert data[key.replace("fresh", "reuse")][2:] == [0, 0]
            print(side, key, requests, "total", sum(requests))
    assert len(seen) == 52


def check_times():
    """Require every metric to meet 3× in every four-round block of each build."""
    builds = [json.loads(gzip.decompress((folder / f"samples-{debug}.json.gz").read_bytes()))
              for debug in ("1", "0")]
    keys = list(read("current"))
    assert len(keys) == 156
    for runs in builds:
        assert len(runs) == 12
        for row in runs:
            assert set(row) == set(sides)
            for side in sides:
                assert list(row[side]) == keys
    for side in sides[:-1]:
        for operation in ("fresh", "reuse", "length"):
            tests = [k for k in keys if k.endswith("/" + operation)]
            assert len(tests) == 52
            worst = {
                k: min(median(r["peer"][k][i] / r[side][k][i] for r in rows[j:j + 4])
                       for rows in builds for j in (0, 4, 8) for i in range(2, 6))
                for k in tests
            }
            print(side, operation, "3x in every block", sum(v >= 3 for v in worst.values()), "/ 52")
            if side == "current":
                print("  below target", ", ".join(k.split("/")[0] for k, v in worst.items() if v < 3))
    for key in ("sint/fresh", "sint/reuse", "words/fresh", "words/reuse", "child-words/fresh",
                "payload-16384/fresh", "control-1-1/fresh"):
        for num, den in (("peer", "current"), ("current", "direct")):
            for debug, rows in zip(("1", "0"), builds, strict=True):
                ratios = [median(row[num][key][i] / row[den][key][i] for row in rows) for i in range(2, 6)]
                print(key, debug, num + "/" + den, "CPU elapsed p50 p99", *(f"{v:.3f}" for v in ratios))


def check_orders():
    orders = read("orders")
    assert set(orders) == {"original", "late", "first-15", "first-16"}
    for order, group in orders.items():
        selected = targets if order in ("original", "late") else ("several-" + order[-2:] + "/fresh",)
        assert set(group["costs"]) == set(selected)
        for key in selected:
            costs = group["costs"][key]
            assert set(costs) == set(sides)
            for side, (ir, calls, total, alloc, other) in costs.items():
                assert ir == alloc + other and [calls, total] == read(side)[key][2:]
                if order in ("original", "late"):
                    assert ir == read(side + ("-late" if order == "late" else ""))[key][1]
            print(order, key, "allocator / other instructions per write",
                  {s: [round(n / 256) for n in costs[s][3:]] for s in sides})
            for debug in ("1", "0"):
                if order == "original":
                    block = (folder / f"samples-{debug}.json.gz").read_bytes()
                    rows = json.loads(gzip.decompress(block))
                    assert len(rows) == 12
                else:
                    rows = group["times"][debug]
                    assert len(rows) == 4
                    assert all(set(column) == set(sides) for column in zip(*rows, strict=True))
                for row in rows:
                    assert set(row) == set(sides)
                    for side in sides:
                        size, n, cpu, elapsed, p50, p99 = row[side][key]
                        assert size == read(side)[key][0] and min(n, cpu, elapsed, p50) > 0 and p99 >= p50
                for label in ("current", "pair", "direct"):
                    for peer in (("peer",) if label == "current" else ("current", "peer")):
                        ratios = [median(r[peer][key][i] / r[label][key][i] for r in rows)
                                  for i in range(2, 6)]
                        print(debug, peer + "/" + label, "CPU elapsed p50 p99",
                              " ".join(f"{v:.3f}" for v in ratios))


for label in sides:
    check_trace(label)
for suffix, n in (("", 156), ("-late", 156), ("-wide", 52)):
    check_costs(suffix, n)
with (folder / "current.csv").open() as f:
    emitted = list(csv.DictReader(f))
assert len(emitted) == 104
for label in ("pair", "direct"):
    with (folder / f"{label}.csv").open() as f:
        assert list(csv.DictReader(f)) == emitted
for name, count in (("trailing", 8), ("suffix", 2)):
    extra = read(name)
    assert len(extra) == count
    for case, results in extra.items():
        assert set(results) == set(sides) and len({r[0] for r in results.values()}) == 1
        print(case, "calls / bytes", {s: results[s][1:] for s in sides})
check_times()
check_orders()
