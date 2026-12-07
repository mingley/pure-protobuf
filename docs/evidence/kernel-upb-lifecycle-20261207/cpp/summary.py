"""Validate the paired corpus and report process CPU and elapsed wall ns/request."""
import csv
import statistics
import sys

with open(sys.argv[1], newline="") as source:
    rows = list(csv.DictReader(source))
assert len(rows) == 16
digest = 7 ^ (3 << 8) ^ (1 << 16) ^ (1 << 24) ^ 1_700_000_000 ^ 0x3ff8000000000000
for index, row in enumerate(rows):
    pair, slot = divmod(index, 2)
    assert int(row["pair"]) == pair + 1 and int(row["slot"]) == slot + 1
    assert row["peer"] == ("pbrs" if (pair + slot) % 2 == 0 else "cpp")
    assert int(row["iterations"]) == 600_000
    assert int(row["digest"]) == (digest * 600_000) % (1 << 64)

for clock in ("cpu_ns", "wall_ns"):
    values = {}
    for peer in ("pbrs", "cpp"):
        v = [int(r[clock]) / int(r["iterations"]) for r in rows if r["peer"] == peer]
        values[peer] = v
        print(f"{clock} {peer} median {statistics.median(v):.2f}, range {min(v):.2f}–{max(v):.2f} ns/request")
    ratios = [a / b for a, b in zip(values["pbrs"], values["cpp"])]
    print(f"paired pbrs/C++ median {statistics.median(ratios):.3f}, range {min(ratios):.3f}–{max(ratios):.3f}")
