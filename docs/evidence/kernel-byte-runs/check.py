"""Validate generated-message controls and the balanced CPU comparisons."""
import json
from pathlib import Path
import sys

sys.path[:0] = ["docs/evidence/kernel-byte-headers", "docs/evidence/kernel-packed-decode"]
from fixtures import cases
from cases import fixtures, WIDTHS
from controls import CONTROLS
import timing

PACKED = timing.SIZES.copy()
import bytes_timing
BYTES = timing.SIZES.copy()

if not __debug__:
    raise SystemExit("Use Python without optimization")
root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent


def profile(folder, arm, names):
    rows = [json.loads(line) for line in (folder / f"{arm}.jsonl").read_text().splitlines()]
    assert len(rows) == len(names)
    values = {r.pop("case"): r for r in rows}
    assert values.keys() == names
    for r in values.values():
        assert r["op"] == "read" and 0 < r["frees"] <= r["requests"] and r["bytes"] > 0
    return values


def counts(folder, names, keys):
    rows = (folder / "base.heap").read_text()
    assert rows == (folder / "fast.heap").read_text()
    entries = {}
    for line in rows.splitlines():
        row = line.split()
        key = tuple(row[:keys])
        assert key not in entries
        values = list(map(int, row[keys:]))
        assert len(values) == (12 if keys == 1 else 6)
        for i in range(0, len(values), 6):
            count, total, live, usable, cleared, after = values[i:i+6]
            assert count > 0 and total >= live > 0 and usable >= live and after >= cleared >= 0
        entries[key] = values
    assert entries.keys() == names
    return entries


def schedules(folder, kind, sizes, focus):
    if not (folder / "timing.jsonl").exists():
        return 0
    main = timing.read(folder, sizes)
    repeat = timing.read(folder / "focus", {k: sizes[k] for k in focus})
    controls = timing.read(folder / "controls", {k: 4 * sizes[k] for k in CONTROLS[kind]})
    return len(main) + len(repeat) + len(controls)


splits = set()
for line in (root / "ordinary/split.txt").read_text().splitlines():
    field, n, m, r, b, f, r2, b2, f2 = map(int, line.split())
    assert (field, n, m) not in splits and (r, b, f) == (r2, b2, f2)
    splits.add((field, n, m))
assert splits == {(k, n, m) for k in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                  for m in (1, 4, n)}
packed = set(dict(fixtures()))
strings = set(dict(cases()))
heap = counts(root / "bytes", {(n,) for n in strings}, 1)
donors = counts(root / "donor", {(k, str(n)) for k in (
    "b1-8", "b2-8", "b3-8", "b8-8", "labels1", "s1-12") for n in (1, 2, 4, 8, 64, 256)}, 2)
blocks = 0
for kind, names, sizes, focus in (("ordinary", packed, PACKED, timing.FOCUS),
                                  ("bytes", strings, BYTES, bytes_timing.FOCUS)):
    original = profile(root / kind, "base", names)
    profiled = {k for k, row in original.items() if "instructions" in row}
    assert profiled == set(sizes) | ({"b9-8"} if kind == "bytes" else set())
    for folder in (root / kind, root / "inline" / kind):
        if not folder.exists():
            continue
        updated = profile(folder, "fast", names)
        for name in names:
            before = original[name].copy()
            after = updated[name].copy()
            if kind == "bytes":
                assert heap[name,][:2] == [before["requests"], before["bytes"]]
            if "instructions" in before:
                assert after.pop("instructions") > 0 and before.pop("instructions") > 0
            assert before == after, name
        blocks += schedules(folder, kind, sizes, focus)
if (root / "ordinary/additional/timing.jsonl").exists():
    sizes = {k: 4 * PACKED[k] for k in ("f2-256", "f6-256", "mixed-1", "blob", "f6-1")}
    blocks += len(timing.read(root / "ordinary/additional", sizes))
print(f"{len(packed)} packed, {len(splits)} split, {len(strings)} byte cases, "
      f"{len(donors)} fusion cases, {blocks} timing blocks")
if len(sys.argv) == 1:
    assert blocks == 3432, "Incomplete published timing schedules"
