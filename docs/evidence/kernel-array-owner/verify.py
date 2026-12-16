"""Check saved generated parse, clone, split and donor metrics from the repo root."""
import json
from pathlib import Path
import sys

sys.path[:0] = ["docs/evidence/kernel-" + s for s in ("packed-decode", "packed", "byte-headers")]
from timing import SIZES
from cases import WIDTHS, fixtures
from fixtures import cases

if not __debug__:
    raise SystemExit("Run Python without optimization")
root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
arms = ("base", "fast")
counts = ("requests", "bytes", "frees")
byte_profile = set(("b1-8 b2-8 b4-8 b5-8 b8-8 b9-8 b16-8 b32-8 b64-8 b256-8 b1024-8 "
                    "b1-0 b16-0 b1024-0 b1-512 b32-512 s1-12 s8-12 s32-12 labels1 labels8 labels32 single empty").split())


def compare(key, old, new):
    assert all(0 < b <= a for a, b in zip(old, new, strict=True)), (key, old, new)


def profiles(folder, inputs, measured):
    def load(arm):
        rows = {}
        for line in (root / folder / f"{arm}.jsonl").read_text().splitlines():
            row = json.loads(line)
            k = row.pop("case")
            assert k not in rows and row.pop("op") == "read", k
            assert set(row) == set(counts) | ({"instructions"} if k in measured else set()), k
            for name, v in row.items():
                n = 8 if name == "instructions" else 1
                assert type(v) in (float, int) and v > 0 and v*n == int(v*n), (k, name)
            rows[k] = row
        assert rows.keys() == inputs >= set(measured)
        return rows

    old, new = map(load, arms)
    for k, a in old.items():
        b = new[k]
        compare(k, [a[m] for m in counts], [b[m] for m in counts])
        if k in measured:
            x, y = a["instructions"], b["instructions"]
            assert 100*y <= 101*x, (k, x, y)
            if k in ("mixed-256", "b1024-8"):
                assert 100*y < 98*x, (k, x, y)
                print(k, f"{x:,.3f} -> {y:,.3f} instructions ({y/x-1:+.2%})")
    return old, new


def table(path, keys, width, metrics):
    rows = {}
    for line in path.read_text().splitlines():
        parts = line.split()
        key, values = tuple(parts[:width]), list(map(int, parts[width:]))
        assert key not in rows and len(values) == metrics and min(values) > 0, (path, key)
        rows[key] = values
    assert rows.keys() == keys, path
    return rows


packed = set(dict(fixtures()))
strings = set(dict(cases()))
assert (len(packed), len(strings), len(SIZES), len(byte_profile)) == (72, 37, 21, 24)
profiles("ordinary", packed, SIZES)
parsed = profiles("bytes", strings, byte_profile)
splits = {(str(f), str(n), str(m)) for f in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
          for m in (1, 4, n)}
for key, row in table(root / "ordinary/split.txt", splits, 3, 6).items():
    compare(key, row[:3], row[3:])

donors = {(s, str(n)) for s in "b1-0 b2-0 b16-0 b1-8 b2-8 b3-8 b8-8 labels1 s1-12".split()
          for n in (1, 2, 4, 8, 64, 256)}
assert (len(splits), len(donors)) == (189, 54)
increases = 0
for folder, keys, width, names in (("bytes", {(s,) for s in strings}, 1, ("parse", "clone")),
                                   ("donor", donors, 2, ("donor",))):
    old, new = (table(root / folder / f"{a}.heap", keys, width, 6*len(names)) for a in arms)
    for key in sorted(keys):
        for i, name in enumerate(names):
            a, b = (rows[key][6*i:6*i+6] for rows in (old, new))
            for stats, counters in zip((a, b), parsed):
                requests, total, live, usable, cleared, after = stats
                assert cleared <= live <= total and live <= usable and cleared <= after <= usable, key
                if name == "parse":
                    assert stats[:2] == [counters[key[0]][k] for k in counts[:2]], key
            compare(key, a[:3] + a[4:5], b[:3] + b[4:5])
            growth = max(b[3]/a[3], b[5]/a[5]) - 1
            if growth > 0:
                increases += 1
                print(name, *key, "glibc live/cleared", a[3::2], "->", b[3::2], f"{growth:+.3%}")
            assert all(100*b[j] <= 101*a[j] for j in (3, 5)), (key, name, a, b)
print("72 packed, 37 bytes, 189 splits, 54 donors, 45 instruction checks passed")
print("No allocation or requested-byte increases,", increases, "glibc usable increases within 1%")
