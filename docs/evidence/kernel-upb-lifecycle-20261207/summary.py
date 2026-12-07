import csv
from pathlib import Path
from statistics import median
import sys

rows = list(csv.DictReader(Path(sys.argv[1]).read_text().splitlines()))
assert len(rows) == 16
ns = {}
for record in rows:
    pair, slot, n, total = [int(record[k]) for k in ("pair", "slot", "iterations", "cpu_ns")]
    name = record["implementation"]
    assert (pair, name) not in ns and name == ("pbrs" if (pair + slot) % 2 == 0 else "upb")
    assert n == 600000 and total > 0
    ns[pair, name] = total / n
ratios = [ns[p, "pbrs"] / ns[p, "upb"] for p in range(8)]
for name in ("pbrs", "upb"):
    cells = [ns[p, name] for p in range(8)]
    print(f"{name} median {median(cells):.3f} ns/decode, range {min(cells):.3f}–{max(cells):.3f}")
print("paired pbrs/upb CPU ratios", " ".join(f"{r:.3f}" for r in ratios))
print(f"median ratio {median(ratios):.3f}, 1.5x-pbrs target ceiling 0.667; faster pairs {sum(r<1 for r in ratios)}/8")
