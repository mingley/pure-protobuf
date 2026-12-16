"""Verify write and size coverage, allocations and retired instruction controls."""
import json
from pathlib import Path
import sys

from timing import BATCH, SCALARS


def profiles(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    cells = {(r["case"], r["op"]): r for r in rows}
    assert len(cells) == len(rows)
    return cells


def check(root):
    for folder, cases, count in [(root, BATCH.split(), 144), (root / "scalar", SCALARS, 10)]:
        base, trial = (profiles(folder / f"{s}.jsonl") for s in ("base", "final"))
        assert len(base) == count and base.keys() == trial.keys()
        seen = set()
        for k, before in base.items():
            after = trial[k]
            for key in ("requests", "frees", "bytes"):
                assert before[key] >= after[key] >= 0, (k, key)
            if "instructions" in before:
                seen.add(k)
                a, b = before["instructions"], after["instructions"]
                limit = .98 if k[1] == "write" and k[0] in ("f2-256", "f3-256", "f6-256") else 1.01
                assert 0 < b <= a * limit, (k, a, b)
                print(*k, a, b, round((b/a-1)*100, 2))
        assert seen == {(case, op) for case in cases for op in ("size", "write")}
    for name, count in (("extra.txt", 139), ("ids.txt", 132)):
        suffix = [line.split() for line in (root / name).read_text().splitlines()]
        assert len(suffix) == 2 * count and len({row[0] for row in suffix}) == count
        saved = 0
        for a, b in zip(suffix[::2], suffix[1::2], strict=True):
            assert (a[1], b[1]) == ("base", "final") and a[0] == b[0] and len(a) == len(b) == 5
            assert all(0 <= int(j) <= int(i) for i, j in zip(a[2:], b[2:], strict=True)), a[0]
            saved += int(b[2]) < int(a[2])
        print(name, saved, "of", count, "use fewer allocations")
    print("Checked 154 allocation rows and 52 instruction costs.")


if __name__ == "__main__":
    check(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
