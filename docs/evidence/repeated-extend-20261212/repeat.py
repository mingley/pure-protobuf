"""Longer CPU checks for the two small controls, larger parse, append and round trip."""
from pathlib import Path
from statistics import median
import json
import os
import sys
import probe

CASES = [("set", 16), ("parse", 16), ("parse", 256), ("append", 64), ("roundtrip", 64)]


def measure():
    os.sched_setaffinity(0, {max(os.sched_getaffinity(0))})
    for i in range(8):
        for j, (op, size) in enumerate(CASES):
            n = 125000 if op == "roundtrip" else 750000
            peers = ("base", "candidate") if (i + j) % 2 else ("candidate", "base")
            times = {peer: probe.run(peer, op, size, "cpu", n) for peer in peers}
            yield [i, op, size, n, *times["base"], *times["candidate"]]


if sys.argv[1:] == ["--run"]:
    data = list(measure())
    with Path("repeat.json").open("x") as f:
        f.write("[\n" + ",\n".join(map(json.dumps, data)) + "\n]\n")
elif not sys.argv[1:]:
    data = json.loads(Path(__file__).with_name("repeat.json").read_text())
else:
    raise SystemExit("use --run to record or no arguments to replay")

if [row[:3] for row in data] != [[i, op, size] for i in range(8) for op, size in CASES]:
    raise ValueError("Incomplete CPU check")
for op, size in CASES:
    paired = []
    for _, name, length, n, b, bw, c, cw in data:
        if min(n, b, bw, c, cw) <= 0:
            raise ValueError("Invalid CPU check")
        if (name, length) == (op, size):
            paired.append((b / n, c / n))
    ratios = [b / c for b, c in paired]
    print(op, size, *(round(median(t), 2) for t in zip(*paired)),
          f"median paired base / candidate {median(ratios):.3f}", sum(r > 1 for r in ratios), "of 8 faster")
