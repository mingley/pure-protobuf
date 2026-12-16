"""Report the generated ID workloads and the separate fixed32 controls."""
import hashlib
from itertools import product
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

from common import measure


def fixed(arm, shape, count, batches=1400):
    row = subprocess.check_output(
        [f"./{arm}.fixed", "pbrs", shape, str(count), str(batches)], text=True
    )
    return [int(i) / (batches * 64) for i in row.strip().split(",")]


def capture_fixed():
    before = measure.cgroup()
    rows = []
    cases = list(product(("copy", "move", "refill"), (16, 256)))
    for block in range(16):
        for shape, count in cases[block % 6:] + cases[:block % 6]:
            order = ("base", "new") if block % 2 else ("new", "base")
            data = {arm: fixed(arm, shape, count) for arm in order}
            rows.append(dict(block=block, shape=shape, count=count, data=data))
    hashes = {arm: hashlib.sha256(Path(arm + ".fixed").read_bytes()).hexdigest()
              for arm in ("base", "new")}
    delta = {k: v - before[k] for k, v in measure.cgroup().items()}
    Path("fixed.json").write_text(json.dumps(dict(rows=rows, sha256=hashes, cgroup_delta=delta)) + "\n")


def report_fixed():
    rows = json.loads(Path("fixed.json").read_text())["rows"]
    assert len(rows) == 96
    costs = [json.loads(Path(arm + "-fixed.json").read_text()) for arm in ("base", "new")]
    for shape, count in product(("copy", "move", "refill"), (16, 256)):
        chosen = [r for r in rows if (r["shape"], r["count"]) == (shape, count)]
        assert [r["block"] for r in chosen] == list(range(16))
        a, b = [cost[shape + str(count)] for cost in costs]
        for row in (a, b):
            assert (row["totals"][1] - row["totals"][0]) / 512 == row["instructions"]
        print(f"{shape}{count} Ir {a['instructions']:.1f} -> {b['instructions']:.1f}")
        for idx, name in enumerate(("cpu", "wall")):
            base, new = [[r["data"][arm][idx] for r in chosen] for arm in ("base", "new")]
            assert min(base + new) > 0
            change = [y / x - 1 for x, y in zip(base, new)]
            print(f"  {name} {median(base):6.2f} -> {median(new):6.2f}  "
                  f"{median(change):+.2%}  {sum(x < 0 for x in change)}/16")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O")
    if "--capture" in sys.argv:
        if "--fixed-first" in sys.argv:
            capture_fixed()
        measure.capture(Path("paired.csv"), "new")
        if "--fixed-first" not in sys.argv:
            capture_fixed()
    measure.report(Path("paired.csv") if Path("paired.csv").exists() else Path("paired.csv.gz"))
    report_fixed()
