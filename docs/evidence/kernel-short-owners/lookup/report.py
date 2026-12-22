"""Validate a record sample set and emit every case, including slowdowns."""
from collections import Counter, defaultdict
import csv
import gzip
from pathlib import Path
import random
from statistics import median
import sys

if not __debug__:
    raise RuntimeError("run with assertions enabled")
root = Path(sys.argv[1])
started, finished = (root / "timing.txt").read_text().splitlines()
assert started.split()[0] < finished
trial = started.split()[5]
assert trial in ("payload", "one")
arms = ["lookup", trial]
roles = ["base", "repeat", *arms, "upb", "upb-fast"]
assert started.split()[1:] == ["screen", *roles]
blocks = range(2 * len(roles))
record_ops = "parse clone parse_read clone_read".split()
expected = {(family + "_" + scale, op)
            for family in ("gm1_proto2", "gm1_proto3", "gm2", "request", "response")
            for scale in ("tiny", "typical") for op in record_ops}
samples = defaultdict(dict)
orders = {}
actual = defaultdict(list)
batches = {}
counts = {}
with gzip.open(root / "raw.csv.gz", "rt") as f:
    for r in csv.DictReader(f):
        key = r["case"], r["operation"]
        role, block = r["role"], int(r["block"])
        n = int(r["batch"])
        cpu, p50, p99 = map(int, (r["cpu_ns"], r["batch_p50_ns"], r["batch_p99_ns"]))
        assert key in expected and 0 < n <= 512 and cpu > 0 and 0 < p50 <= p99
        assert role in roles and block in blocks
        assert batches.setdefault(key, n) == n and (role, block) not in samples[key]
        order = r["order"].split("/")
        assert sorted(order) == sorted(roles) and orders.setdefault((key, block), order) == order
        actual[key, block].append(role)
        samples[key][role, block] = cpu / (256 * n)
with gzip.open(root / "alloc.csv.gz", "rt") as f:
    for r in csv.DictReader(f):
        key, role = (r["case"], r["operation"]), r["role"]
        assert int(r["batch"]) == batches[key]
        assert role in roles and (key, role) not in counts
        counts[key, role] = int(r["calls"]), int(r["requested_bytes"])
        assert min(counts[key, role]) >= 0
assert set(samples) == expected and len(samples) == 40
assert len(counts) == len(samples) * len(roles)
# Independently replay the stock driver's seeded rotations and their reversals.
rng = random.Random(7164)
for key, times in samples.items():
    assert len(times) == len(roles) * len(blocks)
    first = rng.sample(roles, len(roles))
    order = [first[i:] + first[:i] for i in range(len(roles))]
    order += [row[::-1] for row in order]
    rng.shuffle(order)
    for b in blocks:
        assert orders[key, b] == actual[key, b] == order[b]
    for pos in range(len(roles)):
        assert Counter(orders[key, b][pos] for b in blocks) == {r: 2 for r in roles}
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["case", "operation", "candidate", "reference", "candidate_ns", "reference_ns",
                 "reference_over_candidate", "wins", "blocks", "calls_delta_per_batch", "bytes_delta_per_batch"])
deltas = Counter()
for key, times in samples.items():
    for candidate in ["repeat", *arms]:
        deltas[candidate] += counts[key, candidate] != counts[key, "base"]
        for ref in (["base"] if candidate == "repeat" else roles):
            if ref == candidate or (candidate == "lookup" and ref == trial):
                continue
            a = [times[candidate, b] for b in blocks]
            b = [times[ref, b] for b in blocks]
            ratios = [y / x for x, y in zip(a, b)]
            # Cross-allocator counts have distinct semantics. Only subtract Rust peers.
            delta = ([x - y for x, y in zip(counts[key, candidate], counts[key, ref])]
                     if ref in ["base", "repeat", *arms] else ["", ""])
            writer.writerow([*key, candidate, ref, f"{median(a):.4f}", f"{median(b):.4f}",
                             f"{median(ratios):.5f}", sum(v > 1 for v in ratios), len(blocks), *delta])
print(len(samples), "cases,", len(samples) * len(roles) * len(blocks), "samples,",
      len(counts), "allocation checks, changes vs base", dict(deltas), file=sys.stderr)
