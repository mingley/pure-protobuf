"""Check UK-07i memory and instruction captures. Preserve losses in both arms."""
import json
from pathlib import Path
import sys

from fixtures import cases
from cases import WIDTHS, fixtures
sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

if not __debug__:
    raise SystemExit("Run without optimization")
root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent


def load(folder, arm, names):
    rows = [json.loads(line) for line in (folder / f"{arm}.jsonl").read_text().splitlines()]
    assert len(rows) == len(names)
    assert all(r["op"] == "read" and 0 < r["frees"] <= r["requests"] and r["bytes"] > 0 for r in rows)
    index = {r["case"]: r for r in rows}
    assert index.keys() == names
    return index


def heap(folder, arm, keys):
    values = {}
    for line in (folder / f"{arm}.heap").read_text().splitlines():
        row = line.split()
        key = tuple(row[:keys])
        assert key not in values
        numbers = list(map(int, row[keys:]))
        assert len(numbers) == (12 if keys == 1 else 6)
        for i in range(0, len(numbers), 6):
            count, total, live, usable, cleared, after = numbers[i:i+6]
            assert count > 0 and total >= live > 0
            assert usable >= live and after >= cleared >= 0
        values[key] = numbers
    return values


ordinary = root / "ordinary"
packed = set(dict(fixtures()))
old, new = (load(ordinary, arm, packed) for arm in ("base", "pair"))
assert {k for k in old if "instructions" in old[k]} == set(timing.SIZES)
for k in packed:
    assert old[k]["requests"] == new[k]["requests"]
    assert old[k]["bytes"] >= new[k]["bytes"]
    if k in timing.SIZES:
        assert 0 < new[k]["instructions"] <= 1.01 * old[k]["instructions"], k
parts = set()
for line in (ordinary / "split.txt").read_text().splitlines():
    field, n, m, r, b, f, r2, b2, f2 = map(int, line.split())
    assert (field, n, m) not in parts
    parts.add((field, n, m))
    assert r == r2 and f == f2 and b >= b2 > 0
assert parts == {(field, n, m) for field in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                 for m in (1, 4, n)}

folder = root / "bytes"
names = set(dict(cases()))
arms = ("base", "single", "pair")
results = {arm: load(folder, arm, names) for arm in arms}
memory = {arm: heap(folder, arm, 1) for arm in arms}
for arm in arms:
    assert set(memory[arm]) == {(name,) for name in names}
    for name in names:
        case = results[arm][name]
        assert memory[arm][name,][:2] == [case["requests"], case["bytes"]], (arm, name)
for name in names - {"single", "empty"}:
    before, after = results["base"][name], results["pair"][name]
    assert before["requests"] > after["requests"] and before["bytes"] >= after["bytes"]
old, new = (heap(root / "donor", arm, 2) for arm in ("base", "pair"))
assert old.keys() == new.keys() == {(k, str(n)) for k in (
    "b1-8", "b2-8", "b3-8", "b8-8", "labels1", "s1-12") for n in (1, 2, 4, 8, 64, 256)}
print(len(packed), "packed,", len(parts), "split,", len(names), "byte cases,", len(old), "fusion cases")
print("64 one-value donors, live requested bytes", old["b1-8", "64"][2], "→", new["b1-8", "64"][2])
if (folder / "timing.jsonl").is_file():
    timing.read(ordinary, timing.SIZES)
    timing.read(ordinary / "focus", {k: timing.SIZES[k] for k in timing.FOCUS})
    import bytes_timing
    timing.read(folder, timing.SIZES)
    timing.read(folder / "focus", {k: timing.SIZES[k] for k in bytes_timing.FOCUS})
    print("All four process schedules validated")
