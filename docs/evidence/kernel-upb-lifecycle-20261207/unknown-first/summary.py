"""Summarize paired stock/candidate process CPU and allocation counts."""
import csv
import gzip
from collections import defaultdict
from pathlib import Path
from statistics import median

here = Path(__file__).resolve().parent

def read(name):
    with gzip.open(here / name, "rt") as stream:
        return list(csv.DictReader(stream))

timings = defaultdict(lambda: defaultdict(dict))
for row in read("timings.csv.gz"):
    cell = (row["capture"], row["link"], row["shape"])
    block = timings[cell][int(row["block"])]
    assert row["arm"] not in block
    block[row["arm"]] = row

amounts = defaultdict(set)
for row in read("allocations.csv.gz"):
    n = int(row["n"])
    amount = tuple(int(row[key]) for key in ("requests", "requested_bytes"))
    assert all(x % n == 0 for x in amount)
    amounts[row["shape"], row["arm"]].add(tuple(x // n for x in amount))
assert all(len(values) == 1 for values in amounts.values())

print("capture link shape stock_ns candidate_ns upb_ns stock/candidate wins bounds order_medians(stock-first,candidate-first) requests/bytes(stock,candidate,upb)")
for (capture, link, shape), blocks in timings.items():
    assert set(blocks) == set(range(12))
    costs = defaultdict(list)
    pairs = []
    orders = defaultdict(list)
    for arms in blocks.values():
        assert len({r["digest"] for r in arms.values()}) == 1
        assert len({r["n"] for r in arms.values()}) == 1
        for arm, row in arms.items():
            costs[arm].append(int(row["cpu_ns"]) / int(row["n"]))
        ratio = costs["stock"][-1] / costs["candidate"][-1]
        pairs.append(ratio)
        stock_first = int(arms["stock"]["arm_order"]) < int(arms["candidate"]["arm_order"])
        orders[stock_first].append(ratio)
    known = [a for a in ("stock", "candidate", "upb") if a in costs]
    ms = [f"{median(costs[a]):.2f}" for a in known]
    if len(ms) == 2:
        ms.append("-")
    count = ["/".join(str(i) for i in next(iter(amounts[shape, a]))) for a in known]
    order = [f"{median(orders[b]):.3f}" if orders[b] else "-" for b in (True, False)]
    print(capture, link, shape, *ms, f"{median(pairs):.3f}", f"{sum(v > 1 for v in pairs)}/12",
          f"{min(pairs):.3f}..{max(pairs):.3f}", ",".join(order), ",".join(count))
