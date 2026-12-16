"""Repeat all stock/current medians below 0.99 and the earlier no-array losses at 4x batch size."""
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

_, schema, *paths = sys.argv
source, *args = paths or [Path(__file__).resolve().parent]
if schema == "bytes":
    sys.path.insert(0, "docs/evidence/kernel-byte-headers")
    import bytes_timing  # install byte batch sizes
assert schema in ("ordinary", "bytes")
source = Path(source)
control = {"empty", "scalar", "blob"} if schema == "ordinary" else {"empty", "single"}
for group in ("run", "repeat"):
    rows = timing.read(source / group / schema, timing.SIZES)
    for name in timing.SIZES:
        ratio = median(r["base"][0] / r["fast"][0] for r in rows if r["case"] == name)
        if ratio < 0.99:
            control.add(name)
timing.SIZES = {k: n*4 for k, n in timing.SIZES.items() if k in control}
assert timing.SIZES
if args:
    assert len(args) == 1
    timing.measure(Path(args[0]))
else:
    for key in timing.SIZES:
        rows = [r for r in timing.read(source / "controls" / schema, timing.SIZES) if r["case"] == key]
        change = [median(r[v][0] / r["fast"][0] for r in rows) for v in ("base", "again")]
        print(schema, key, "stock/current, repeat/current", *(f"{n:.4f}" for n in change))
