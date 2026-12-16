"""Compare the public packed-decode probe, including split runs and partial controls."""
from pathlib import Path
import json
import sys

sys.path[:0] = ["docs/evidence/kernel-packed-decode", "docs/evidence/kernel-packed"]
from cases import WIDTHS, fixtures
from timing import SIZES

if not __debug__:
    raise SystemExit("Run Python without optimization")
root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent


def load(arm):
    rows = [json.loads(line) for line in (root / f"{arm}.jsonl").read_text().splitlines()]
    index = {r["case"]: r for r in rows}
    assert len(index) == len(rows) == 72 and index.keys() == dict(fixtures()).keys()
    assert {k for k, r in index.items() if "instructions" in r} == set(SIZES)
    return index


before, after = map(load, ("base", "fast"))
for name, prev in before.items():
    now = after[name]
    assert now["op"] == prev["op"] == "read"
    for key in ("requests", "bytes", "frees"):
        assert 0 < now[key] == prev[key], (name, key)
    if name in SIZES:
        delta = now["instructions"] / prev["instructions"] - 1
        assert delta <= (-0.02 if name in ("empty", "scalar", "f2-1") else 0.01), name
        print(name, "instruction change", f"{delta:+.2%}")

split = set()
for line in (root / "split.txt").read_text().splitlines():
    field, n, m, *values = map(int, line.split())
    assert len(values) == 6 and values[:3] == values[3:] and min(values) > 0
    assert (field, n, m) not in split
    split.add((field, n, m))
assert split == {(field, n, m) for field in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                 for m in (1, 4, n)}

controls = {}
for line in (root / "controls.jsonl").read_text().splitlines():
    row = json.loads(line)
    key = row["arm"], row["case"]
    assert key not in controls and row["instructions"] > 0
    controls[key] = row["instructions"]
cases = ("leaf", "prefix", "nested", "first", "absent", "repeated")
assert controls.keys() == {(arm, case) for arm in ("base", "fast") for case in cases}
for case in cases:
    delta = controls["fast", case] / controls["base", case] - 1
    assert delta <= 0.01, case
    print(case, "instruction change", f"{delta:+.2%}")
print(len(before), "canonical,", len(split), "split,", len(SIZES), "packed and",
      len(cases), "proto2 instruction checks passed")
