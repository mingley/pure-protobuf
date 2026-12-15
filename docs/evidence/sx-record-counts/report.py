"""Replay the three filtered profiles and all six timing blocks."""
import json
import argparse
from pathlib import Path
from statistics import median

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("directory", nargs="?", type=Path, default=Path(__file__).resolve().parent)
parser.add_argument("--times", default="times.jsonl")
args = parser.parse_args()
HERE = args.directory
modes = ("parse", "first", "second", "read", "forward", "edit", "numbers", "small")
names = ("base", "trial", "prost")
stats = {k: json.loads((HERE / f"{k}.json").read_text()) for k in names}
blocks = {}
for line in (HERE / args.times).read_text().splitlines():
    row = json.loads(line)
    b, m, t = row["block"], row["mode"], row["times"]
    order = names[b//2:] + names[:b//2]
    if tuple(t) != (order[::-1] if b % 2 else order) or (b, m) in blocks:
        raise ValueError("wrong order or duplicate sample")
    for cpu, p50, p99 in t.values():
        if not (0 < cpu < float("inf") and 0 < p50 <= p99 < float("inf")):
            raise ValueError("invalid measurement")
    blocks[b, m] = t
if set(blocks) != {(b, m) for b in range(6) for m in modes}:
    raise ValueError("incomplete timing grid")


def series(mode, name, i):
    return [blocks[b, mode][name][i] for b in range(6)]


for title, headings, fields in [
    ("Work", ("Requests", "Bytes", "Instructions"), ("calls", "bytes", "ir")),
    ("Time", ("CPU ns", "p50 ns", "p99 ns"), (0, 1, 2)),
]:
    print(f"| {title} | " + " | ".join(headings) + " |")
    print("| --- | ---: | ---: | ---: |")
    for m in modes:
        line = [m]
        for f in fields:
            values = [
                stats[k][m][f] if isinstance(f, str) else median(series(m, k, f))
                for k in names
            ]
            line.append(" / ".join(f"{x:,.0f}" for x in values))
        print("| " + " | ".join(line) + " |")
    print()
for m in modes:
    cpu = [y / x for x, y in zip(series(m, "base", 0), series(m, "trial", 0))]
    print(f"{m:8} CPU change {median(cpu)-1:+.1%}, lower in {sum(x<1 for x in cpu)}/6 blocks")
