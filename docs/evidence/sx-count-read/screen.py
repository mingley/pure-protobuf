"""Show where reserving on the existing vector exceeded the work limit."""
import json
from pathlib import Path
import sys

from reads import m


def screen(root, name):
    base = (root / "base.jsonl").read_text().splitlines()
    first = (root / name).read_text().splitlines()
    count = 0
    for key, old, new in zip(m.LIVE + m.CELLS, base, first, strict=True):
        a, b = json.loads(old), json.loads(new)
        if tuple(a[:2]) != key or tuple(b[:2]) != key:
            raise ValueError(key)
        before, after = (m.numbers(x[2:], 4) for x in (a, b))
        if key in m.LIVE:
            if before != after:
                raise ValueError(key)
            continue
        if before[2] != 4 or after[2] != 4 or min(before[3], after[3]) == 0:
            raise ValueError(key)
        if any(y > x for x, y in zip(before[:2], after[:2])):
            raise ValueError(key)
        change = after[3] / before[3] - 1
        if change > 0.01:
            count += 1
            print(*key, f"{change:+.3%}")
    print(count, "of", len(m.CELLS), "over +1% instructions")


if __name__ == "__main__":
    root = (Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
    for name in ("reserve.jsonl", "count-ones/trial.jsonl", "trial.jsonl"):
        print(name)
        screen(root, name)
