"""Compare full RPC allocation and instruction slopes against the assigned baseline."""
import json
from pathlib import Path
from statistics import median


def rows(name):
    return [json.loads(r) for r in Path(name + ".jsonl").read_text().splitlines()]


ops = ("burst", "tight", "download", "unary", "bidi")
assert len(rows("check")) == 2 * 2 * len(ops)
wins = []
for sample, n, fields, widths in (
    ("count", 512, ("alloc", "alloc_bytes"), (54, 1024)),
    ("cg", 128, ("ir",), (1024,)),
):
    data = rows(sample)
    for op in ops:
        for width in widths:
            cells = {}
            for role in ("base", "terminal"):
                selected = [r for r in data if (r["role"], r["op"], r["width"]) == (role, op, width)]
                assert len(selected) == 6
                costs = {}
                sizes = {r["future"] for r in selected}
                assert len(sizes) == 1
                costs["future"] = sizes.pop()
                for metric in fields:
                    slopes = []
                    for rep in range(3):
                        pair = {r["calls"]: r[metric] for r in selected if r["repetition"] == rep}
                        slopes.append((pair[n + 8] - pair[40]) / (n - 32))
                    costs[metric] = median(slopes)
                cells[role] = costs
            old, new = cells["base"], cells["terminal"]
            print(sample, op, width, old, "→", new)
            assert new["future"] <= old["future"]
            for field in fields:
                assert new[field] <= 1.02 * old[field]
                if op == "burst" and width == 1024 and field in ("alloc", "ir"):
                    wins.append(new[field] <= 0.98 * old[field])
print("Resource gate passed" if any(wins) else "HOLD: less than 2% measured gain on the four-reply burst")
