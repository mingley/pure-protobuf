"""Check the two packed cache layouts, allocation windows and regression limits."""
from pathlib import Path
import csv
import json
import sys

root = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent


def load(name):
    return json.loads((root / f"{name}.json").read_text())


roles = ("base", "trial", "split", "inline15", "inline16")
work = {k: load(k) for k in (*roles, "prost")}
base = work["base"]
calls = load("calls")
assert len(base) == 23
for role, profile in work.items():
    assert profile.keys() == base.keys()
    # Inlining changed no allocation samples on either variant.
    src = {"inline15": "trial", "inline16": "split"}.get(role, role)
    windows = load(src + "-alloc")
    assert windows.keys() == base.keys()
    for mode, p in profile.items():
        a = windows[mode]
        assert a["first"] == [p["calls"], p["bytes"]]
        assert a["five"] == [x + 4 * y for x, y in zip(a["first"], a["next_four_mean"])]
        assert p["ir"] > 0
    if role == "prost":
        continue
    for mode, c in calls[role].items():
        assert c["recorded"] == profile[mode]["ir"]
    for mode in ("rewrite", "again"):
        assert calls[role][mode]["prepare_inclusive"] == 0

print("Output buffer capacity after editing, in bytes")
for role in ("base", "trial", "split"):
    with (root / f"{role}-storage.csv").open() as f:
        rows = list(csv.DictReader(f))
    inputs = {(r["shape"], r["shared"]): r for r in rows}
    shapes = ["empty", "one", "many", "long", "14", "15", "16", "17", "18"]
    assert len(inputs) == len(rows) == 2 * len(shapes)
    for shape in shapes:
        a, b = (inputs[shape, k] for k in ("false", "true"))
        assert all(a[k] == b[k] for k in a if k != "shared")
        assert int(a["field"]) == 8 * (1000 if shape == "many" else 1)
        assert int(a["boxed"]) == (0 if shape == "empty" else 13 * int(a["field"]))
    print(role, " ".join(f"{k}={inputs[k, 'true']['encoded']}" for k in shapes))

for role in roles[1:]:
    print(f"\n{role} compared with base, change in requests / bytes / instructions")
    for mode, p in work[role].items():
        b = base[mode]
        if p == b:
            continue
        pct = p["ir"] / b["ir"] - 1
        over = any(p[k] > 1.01 * b[k] for k in ("ir", "calls"))
        print(f"{mode:16} {p['calls'] - b['calls']:+5} {p['bytes'] - b['bytes']:+7} "
              f"{pct:+8.3%}" + ("  exceeds 1%" if over else ""))
