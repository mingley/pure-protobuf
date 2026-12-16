"""Check entire captures and compare paired allocations and Callgrind counts."""
import json
from pathlib import Path
import sys


def profiles(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    data = {(r["case"], r["op"]): r for r in rows}
    assert len(rows) == len(data)
    return data


def check(root):
    for folder, total, count in [(root, 144, 42), (root / "scalar", 10, 10)]:
        old, new = (profiles(folder / f"{arm}.jsonl") for arm in ("base", "final"))
        assert old.keys() == new.keys() and len(old) == total
        assert all(op in ("size", "write") and (case, "size") in old and (case, "write") in old
                   for case, op in old)
        n = 0
        for key, a in old.items():
            b = new[key]
            assert a.keys() == b.keys()
            for k in ("requests", "bytes", "frees"):
                assert 0 <= b[k] <= a[k], (key, k)
            if "instructions" in a:
                n += 1
                assert 0 < b["instructions"] <= 1.01 * a["instructions"], key
            if key[1] == "write" and key[0] in ("varint", "mixed-256", "negative-first", "long-pair", "small-long-pair", "mixed-1"):
                assert b["requests"] < a["requests"] and b["instructions"] <= 0.98 * a["instructions"]
                print(key[0], *(f"{a[k]:g} → {b[k]:g}" for k in ("requests", "bytes", "instructions")))
        assert n == count
    for name, count in [("extra", 139), ("ids", 132)]:
        rows = [r.split() for r in (root / (name + ".txt")).read_text().splitlines()]
        assert len(rows) == 2 * count and len({r[0] for r in rows}) == count
        for a, b in zip(rows[::2], rows[1::2], strict=True):
            assert len(a) == len(b) == 5 and a[0] == b[0] and (a[1], b[1]) == ("base", "final")
            assert all(0 <= int(y) <= int(x) for x, y in zip(a[2:], b[2:], strict=True)), (a, b)
            if name == "ids":
                assert int(b[2]) < int(a[2])


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O")
    check(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent)
