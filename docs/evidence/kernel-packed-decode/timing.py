"""Balance the 24 process orders with a second run of the original executable."""
from itertools import permutations
import json
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

SEED = 7164
ARMS = ("base", "again", "fast", "upb")
SIZES = {
    "f2-256": 96, "f3-256": 96, "f6-256": 96, "mixed-256": 16,
    "f2-1": 256, "f2-8": 256, "f6-1": 256, "f16-8": 256, "f2048-8": 256,
    "f4-32": 256, "f5-16": 256, "mixed-1": 96, "scalar": 256,
    "empty": 256, "blob": 256, "suffix": 256, "suffix-wide": 256,
    "varint": 128, "negative-first": 256, "long-pair": 256, "small-long-pair": 256,
}


FOCUS = ("f2-256", "f3-256", "f6-256", "mixed-256", "f6-1",
                 "empty", "negative-first", "long-pair")


def schedule(sizes=None):
    sizes = SIZES if sizes is None else sizes
    rng = random.Random(SEED)
    items = [(name, order) for order in permutations(ARMS) for name in sizes]
    rng.shuffle(items)
    return items


def measure(root):
    for name, order in schedule():
        src = root / "data" / name
        row = dict(case=name, n=SIZES[name])
        for arm in order:
            if arm == "upb":
                cmd = [root / "peer", root / "desc", src]
            else:
                path = root / ("base" if arm == "again" else arm)
                cmd = [path / "time", src, "read"]
            data = subprocess.check_output([*cmd, str(SIZES[name])], text=True)
            row[arm] = list(map(int, data.split()))
        print(json.dumps(row, separators=(",", ":")), flush=True)


def read(root, sizes):
    rows = [json.loads(s) for s in (root / "timing.jsonl").read_text().splitlines()]
    for row, (name, order) in zip(rows, schedule(sizes), strict=True):
        if row["case"] != name or row["n"] != sizes[name] or list(row)[2:] != list(order):
            raise ValueError(f"unexpected decode measurement for {name}")
        for k in ARMS:
            cpu, p50, p99 = row[k]
            if not (cpu > 0 and 0 < p50 <= p99):
                raise ValueError(f"invalid {k} measurement for {name}")
    return rows


def report(root):
    rows = read(root, SIZES)
    print("case, CPU ns before / repeat / after / C upb, paired repeat / before, "
          "before / after, C upb / after, wins vs before and C, 2x vs C, p50 and p99 wall ns per batch / n")
    for name, n in SIZES.items():
        group = [r for r in rows if r["case"] == name]
        ratios = [[r[a][0] / r[b][0] for r in group] for a, b in (
            ("again", "base"), ("base", "fast"), ("upb", "fast"))]
        estimates = [[round(median(r[a][i] for r in group) / scale, 2)
                      for a in ARMS] for i, scale in enumerate((n * 256, n, n))]
        print(name, estimates[0], [round(median(p), 4) for p in ratios],
              [sum(x > 1 for x in p) for p in ratios[1:]],
              sum(x >= 2 for x in ratios[-1]), *estimates[1:])


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Use Python without optimization")
    if "--focus" in sys.argv:
        sys.argv.remove("--focus")
        SIZES = {k: SIZES[k] for k in FOCUS}
    if len(sys.argv) == 3 and sys.argv[1] == "measure":
        measure(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
