"""Verify PK-18o's stored controls and show where reflection misses the target."""
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

if not __debug__ or len(sys.argv) > 2:
    sys.exit("usage: python3 -B check.py [RESULTS_DIRECTORY]")
folder = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent
sides = ("current", "checked", "shape", "peer")
targets = ("words-9/length", "double-9/length")
controls = ("several-9/length", "words/length", "double/length", "one/reuse")


def read(name):
    return json.loads((folder / f"{name}.json").read_text())


def rows(name):
    with (folder / f"{name}.csv").open() as f:
        return list(csv.DictReader(f))


def compare(suffix, count):
    before = read("current" + suffix)
    assert len(before) == count
    for side in sides[1:]:
        after = read(side + suffix)
        assert list(before) == list(after)
        increases, extra = {}, []
        for k, (size, ir, calls, requested) in before.items():
            n, cost, alloc, total = after[k]
            assert size == n and min(cost, ir) > 0 and total >= alloc >= 0
            increases[k] = 100 * (cost / ir - 1)
            if alloc > calls or total > requested:
                extra.append(k)
        if side == "peer":
            continue
        over = [k for k in before if increases[k] > 1]
        worst = max(increases, key=increases.get)
        print(side + suffix, len(over), "/", count, "over 1% Ir, peak",
              worst, f"{increases[worst]:+.2f}%, extra allocations or bytes", extra)
        if side == "checked":
            assert not over and not extra
            if suffix in ("", "-late"):
                for key in targets:
                    assert increases[key] <= -2 and after[key][2:] == [0, 0]
                    print(key, "Ir/call", before[key][1] / 256, "->", after[key][1] / 256)


def check_writes():
    writes = rows("current")
    assert len(writes) == 104 and writes == rows("checked") == rows("shape")
    for side in sides:
        data = read(side)
        seen = set()
        for line in (folder / f"{side}.trace").read_text().splitlines():
            key, size, sizes = line.split(maxsplit=2)
            allocations = json.loads(sizes)
            assert key.endswith("/fresh") and key not in seen
            seen.add(key)
            assert [int(size), len(allocations), sum(allocations)] == [data[key][i] for i in (0, 2, 3)]
        assert len(seen) == 52
        # Late-order keys label the slots, before the inputs were exchanged.
        late = read(side + "-late")
        swap = {"child-words": "control-2-2", "control-2-2": "child-words"}
        for key, row in late.items():
            name, op = key.split("/")
            original = data[swap.get(name, name) + "/" + op]
            assert [row[0], *row[2:]] == [original[0], *original[2:]]


def ratio(block, key, a, b):
    return [median(r[a][key][i] / r[b][key][i] for r in block) for i in range(2, 6)]


def timings():
    full = {d: json.loads(gzip.decompress((folder / f"samples-{d}.json.gz").read_bytes()))
            for d in ("1", "0")}
    assert all(len(rows) == 12 for rows in full.values())
    keys = list(read("current"))
    for op in ("fresh", "reuse", "length"):
        selected = [k for k in keys if k.endswith("/" + op)]
        assert len(selected) == 52
        for side in sides[:-1]:
            missed = [k.split("/")[0] for k in selected
                      if any(min(ratio(rows[i:i + 4], k, "peer", side)) < 3
                             for rows in full.values() for i in (0, 4, 8))]
            print(op, side, "3x in every block", 52 - len(missed), "/ 52")
            if side in ("current", "checked"):
                print("  below target", side, ", ".join(missed))
    for key in (*targets, "words/reuse", "double/reuse"):
        for debug, rounds in full.items():
            print(key, debug, "peer/current CPU elapsed p50 p99",
                  *(f"{v:.3f}" for v in ratio(rounds, key, "peer", "current")))
    losses = [k for k in keys
              if all(ratio(rows[i:i + 4], k, "current", "checked")[0] < 1
                     for rows in full.values() for i in (0, 4, 8))]
    print("CPU loss in all six original blocks", ", ".join(losses))
    orders = read("orders")
    assert set(orders) == {"original", "late", "first-double-9", "first-words-9", "first-one"}
    for key in targets + controls:
        ratios = [ratio(full[d] if name == "original" else group["times"][d],
                        key, "current", "checked")[0]
                  for name, group in orders.items() for d in ("1", "0")]
        print(key, "CPU gains across orders and builds", sum(x > 1 for x in ratios), "/", len(ratios))
    for name, group in orders.items():
        selected = targets + controls
        assert set(group["costs"]) == set(selected)
        for key in selected:
            costs = group["costs"][key]
            assert set(costs) == set(sides)
            for side, (ir, calls, total, alloc, other) in costs.items():
                assert ir == alloc + other and [calls, total] == read(side)[key][2:]
                if name in ("original", "late"):
                    assert ir == read(side + ("-late" if name == "late" else ""))[key][1]
            limit = 98 if key in targets else 101
            assert costs["checked"][0] * 100 <= costs["current"][0] * limit
            for d in ("1", "0"):
                block = full[d] if name == "original" else group["times"][d]
                assert len(block) == (12 if name == "original" else 4)
                for i in range(0, len(block), 4):
                    assert all(set(col) == set(sides) for col in zip(*block[i:i + 4], strict=True))
                for run in block:
                    sizes = set()
                    for side in sides:
                        size, n, cpu, elapsed, p50, p99 = run[side][key]
                        sizes.add((size, n))
                        assert size == read(side)[key][0] and min(n, cpu, elapsed, p50) > 0 and p99 >= p50
                    assert len(sizes) == 1
                if name == "original":
                    ratios = [ratio(block[i:i+4], key, "current", "checked")[0] for i in (0, 4, 8)]
                    print(key, d, "baseline / trial CPU by block", *(f"{v:.3f}" for v in ratios))
                for a, b in (("shape", "current"), ("shape", "checked"),
                             ("current", "checked"), ("peer", "checked")):
                    print(name, key, d, a + "/" + b, "CPU elapsed p50 p99",
                          *(f"{v:.3f}" for v in ratio(block, key, a, b)))


for suffix, count in (("", 156), ("-late", 156), ("-wide", 156), ("-suffix", 30)):
    compare(suffix, count)
check_writes()
timings()
