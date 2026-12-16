"""Check both generated consumers and compare allocation and instruction deltas."""
from pathlib import Path
from runpy import run_path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "sparse"))
sparse = run_path(str(HERE.parent / "sparse" / "check.py"))
TARGETS = {"all", "varint"}
for label in ("a", "b"):
    root = (Path(sys.argv[1]) if len(sys.argv) > 1 else HERE) / label
    for folder, cases, count in [(root, sparse["BATCH"].split(), 144),
                                 (root / "scalar", sparse["SCALARS"], 10)]:
        a, b = (sparse["profiles"](folder / f"{role}.jsonl") for role in ("base", "final"))
        assert len(a) == count and a.keys() == b.keys()
        for k, before in a.items():
            for name in ("requests", "bytes", "frees"):
                assert before[name] == b[k][name] >= 0
        for case in cases:
            for op in ("size", "write"):
                key = case, op
                old, new = (data[key]["instructions"] for data in (a, b))
                limit = 0.98 if op == "size" and case in TARGETS else 1.01
                assert 0 < new <= old * limit, (label, key, old, new)
                print(label, case, op, old, new, round((new/old-1)*100, 2))
    for name, count in (("extra", 139), ("ids", 132)):
        rows = [line.split() for line in (root / f"{name}.txt").read_text().splitlines()]
        assert len(rows) == 2 * count and len({r[0] for r in rows}) == count
        for a, b in zip(rows[::2], rows[1::2], strict=True):
            assert a[0] == b[0] and (a[1], b[1]) == ("base", "final")
            assert len(a) == len(b) == 5 and a[2:] == b[2:]
