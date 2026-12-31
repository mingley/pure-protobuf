"""Print medians and paired ratios. usage: summary.py {rpc|codec} FILE..."""
import csv, statistics, sys
from collections import defaultdict

mode, files = sys.argv[1], sys.argv[2:]
rows = [row for name in files for row in csv.DictReader(open(name))]
if mode == "codec":
    table = defaultdict(dict)
    for row in rows:
        table[row["shape"], row["step"]][row["codec"]] = float(row["median_ns"])
    codecs = ["raw", "prost", "control", "fast", "before", "pbrs"]
    print("median ns".ljust(30) + "".join(c.rjust(9) for c in codecs))
    for key, cell in table.items():
        print(" ".join(key).ljust(30) + "".join(f"{cell[c]:9.0f}" for c in codecs))
    raise SystemExit
fields = ["rps", "server_us", "client_us", "p50_us", "p99_us", "server_busy"]
cells = defaultdict(list)
for row in rows:
    cells[row["shape"], row["codec"]].append([float(row[f]) for f in fields])
print("shape    codec        rps server_us client_us  p50_us  p99_us busy | against prost: rps [range] wins, server CPU")
for (shape, codec), blocks in cells.items():
    base = cells[shape, "prost"]
    rps = [a[0] / b[0] for a, b in zip(blocks, base)]
    cpu = [a[1] / b[1] for a, b in zip(blocks, base)]
    m = [statistics.median(c) for c in zip(*blocks)]
    print(f"{shape:8} {codec:8} {m[0]:7.0f} {m[1]:9.2f} {m[2]:9.2f} {m[3]:7.0f} {m[4]:7.0f} {m[5]:4.2f} | "
          f"{statistics.median(rps):.3f} [{min(rps):.2f}-{max(rps):.2f}] {sum(r > 1 for r in rps)}/{len(rps)}, {statistics.median(cpu):.3f}")
