"""Verify the retained balanced samples and report ns per decode."""
import csv
from itertools import product
from pathlib import Path
from statistics import median

samples = {}
positions = {}
with Path(__file__).with_name("samples.csv").open() as source:
    for row in csv.DictReader(source):
        run, block, depth, position, count, elapsed, checksum = (
            int(row[key])
            for key in ("run", "block", "depth", "position", "iterations", "elapsed_ns", "checksum")
        )
        variant, operation, impl = (row[key] for key in ("variant", "read", "implementation"))
        assert variant == ("base", "candidate", "candidate", "base")[run]
        assert count == 300_000 and elapsed > 0
        assert int(row["wire_bytes"]) == 4 * depth - 2
        assert checksum == count * (depth if operation == "root" else depth * (depth + 1) // 2)
        key = (run, block, depth, operation, impl)
        assert key not in samples
        samples[key] = elapsed / count
        positions[key] = position

runs, blocks = range(4), range(6)
depths, operations, codecs = [1, 4, 8], ["root", "full"], ["default", "owned", "prost"]
assert set(samples) == set(product(runs, blocks, depths, operations, codecs))
for run, depth, operation, impl in product(runs, depths, operations, codecs):
    assert sorted(positions[run, block, depth, operation, impl] for block in blocks) == [0, 0, 1, 1, 2, 2]

print("depth read   base default/owned/Prost ns    candidate/base paired median by implementation")
for depth, operation in product(depths, operations):
    times, ratios = [], []
    for impl in codecs:
        times.append(median(samples[run, b, depth, operation, impl] for run in (0, 3) for b in blocks))
        ratios.append(median(
            samples[candidate, b, depth, operation, impl] / samples[base, b, depth, operation, impl]
            for candidate, base in [(1, 0), (2, 3)] for b in blocks
        ))
    print(f"{depth:5} {operation:5}  " + " / ".join(f"{n:6.1f}" for n in times)
          + "               " + " / ".join(f"{ratio:6.3f}" for ratio in ratios))
