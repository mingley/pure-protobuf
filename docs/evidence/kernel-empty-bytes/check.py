"""Check parse, clone, fused donors and paired CPU schedules for UK-07k."""
import json
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

PACKED = timing.SIZES.copy()
import repeat

BYTES = timing.SIZES.copy()
if not __debug__:
    raise SystemExit("Use Python without optimization")
saved = Path(__file__).resolve().parent
root = Path(sys.argv[1]) if len(sys.argv) > 1 else saved


def rows(path):
    items = {}
    for line in path.read_text().splitlines():
        row = json.loads(line)
        name = row.pop("case")
        assert name not in items and row["op"] == "read"
        items[name] = row
    return items


def heap(folder, key_size):
    def read(arm):
        out = {}
        for line in (folder / f"{arm}.heap").read_text().splitlines():
            tokens = line.split()
            key = tuple(tokens[:key_size])
            assert key not in out
            nums = list(map(int, tokens[key_size:]))
            assert len(nums) == (12 if key_size == 1 else 6)
            out[key] = nums
        return out
    old, new = read("base"), read("fast")
    assert old.keys() == new.keys()
    for key, counts in old.items():
        if key[0].endswith("-0"):
            assert all(0 < b < a for a, b in zip(counts[:6], new[key][:6], strict=True)), key
            if key_size == 1:
                # Clones continue to use owned headers. Allocator rounding
                # can change usable sizes even for identical requests.
                assert counts[6:9] == new[key][6:9] and counts[10] == new[key][10]
        else:
            assert counts == new[key], key
    return old, new


old, new = heap(root / "bytes", 1)
before, after = (rows(root / f"bytes/{name}.jsonl") for name in ("base", "fast"))
assert before.keys() == after.keys() == {k for k, in old} and len(before) == 37
for name in before:
    for profile, allocation in ((before, old), (after, new)):
        assert [profile[name]["requests"], profile[name]["bytes"]] == allocation[name,][:2]
    if name.endswith("-0") and name in BYTES:
        assert 0 < after[name]["instructions"] < before[name]["instructions"]
donors, _ = heap(root / "donor", 2)
assert donors.keys() == {(name, str(n)) for name in
    "b1-0 b2-0 b16-0 b1-8 b2-8 b3-8 b8-8 labels1 s1-12".split() for n in (1, 2, 4, 8, 64, 256)}
packed = rows(root / "ordinary/base.jsonl")
updated = rows(root / "ordinary/fast.jsonl")
assert len(packed) == 72 and updated.keys() == packed.keys()
for name, prior in packed.items():
    changed = updated[name]
    if name in PACKED:
        assert changed.pop("instructions") > 0 and prior.pop("instructions") > 0
    assert prior == changed, name
parts = (root / "ordinary/split.txt").read_text().splitlines()
assert len(parts) == 189 and all(row.split()[3:6] == row.split()[6:] for row in parts)
print("72 packed, 189 splits, 37 parse/clone and 54 donor cases")
if root == saved or (root / "bytes/timing.jsonl").exists():
    for schema, sizes, focus in (("ordinary", PACKED, timing.FOCUS), ("bytes", BYTES, repeat.FOCUS)):
        timing.read(root / schema, sizes)
        timing.read(root / schema / "focus", {k: sizes[k] for k in focus})
        for scope in ("controls", "additional", "short"):
            folder = root / schema / scope
            subset = json.loads((folder / "sizes.json").read_text())
            assert all(n == (3 if scope == "short" else 4) * sizes[k] for k, n in subset.items())
            timing.read(folder, subset)
    wide = {k: 384 for k in ("f4-256", "f5-256", "f16-256", "f2048-256")}
    timing.read(root / "ordinary/wide", wide)
    timing.read(root / "ordinary/repeat", wide)
    print("CPU schedules and longer controls verified")
if root == saved:
    for version, name in (("owned", "varint"), ("borrowed", "mixed-256"), ("repeated", "varint"), ("typed", "mixed-256")):
        groups = {}
        for line in (root / "held" / f"{version}.jsonl").read_text().splitlines():
            row = json.loads(line)
            phase = row.pop("schedule")
            assert row["case"] == name
            assert row["n"] == PACKED[name] * (1 if phase in ("full", "focus") else 4)
            assert set(row) == {"case", "n", *timing.ARMS}
            groups.setdefault(phase, set()).add(tuple(row)[2:])
        assert "full" in groups and "controls" in groups
        assert all(len(orders) == 24 for orders in groups.values())
    print("Held control orders verified")
