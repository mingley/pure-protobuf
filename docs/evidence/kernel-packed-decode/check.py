"""Verify packed decode controls from checked-in data or a new scratch run."""
from pathlib import Path
from timing import SIZES
import json
import sys

if not __debug__:
    raise SystemExit("Use Python without optimization")
sys.path.insert(0, 'docs/evidence/kernel-packed')
from cases import WIDTHS, fixtures

root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
cases = dict(fixtures())


def load(arm):
    rows = list(map(json.loads, (root / f"{arm}.jsonl").read_text().splitlines()))
    by_name = {r["case"]: r for r in rows}
    assert len(rows) == len(cases) == len(by_name) == 72
    assert set(cases) == set(by_name)
    assert {k for k, r in by_name.items() if "instructions" in r} == set(SIZES)
    return by_name


base, fast = map(load, ("base", "fast"))
for name, prior in base.items():
    after = fast[name]
    assert prior["op"] == after["op"] == "read"
    for metric in ("requests", "bytes", "frees"):
        assert 0 < after[metric] <= prior[metric], (name, metric)
    if name in SIZES:
        ceiling = 0.98 if name in ("f2-256", "f3-256", "f6-256", "mixed-256") else 1.01
        assert 0 < after["instructions"] <= prior["instructions"] * ceiling, name
        print(name, prior["requests"], after["requests"], prior["bytes"], after["bytes"],
              round(100 * (after["instructions"] / prior["instructions"] - 1), 2))
seen = set()
for line in (root / "split.txt").read_text().splitlines():
    f, n, m, req, size, free, req2, size2, free2 = map(int, line.split())
    assert min(req2, size2, free2) > 0 and req2 <= req and size2 <= size and free2 <= free
    assert (f, n, m) not in seen
    seen.add((f, n, m))
assert seen == {(f, n, m) for f in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                for m in (1, 4, n)}
print(len(cases), "canonical,", len(seen), "split and", len(SIZES), "instruction checks passed")
