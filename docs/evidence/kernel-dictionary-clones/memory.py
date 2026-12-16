"""Check the two sparse builds, original donors and extra fused deep copies."""
from collections import defaultdict
from itertools import product
from pathlib import Path
from runpy import run_path
import sys

prior = run_path("docs/evidence/kernel-split-values/shapes.py")
columns = "requests total live usable cleared retained peak".split()


def copies(root):
    arms = [(root / f"{arm}.heap").read_text().splitlines() for arm in ("base", "fast")]
    cases = product("unique8 unique256 unique1024 split1024 draw16 labels16 pairs1024 draw32".split(),
                    (0, 4, 16, 64, 256), (1, 2, 8, 32))
    for key, before, after in zip(cases, *arms, strict=True):
        rows = []
        for row in (before, after):
            name, prefix, count, numbers = row.split(maxsplit=3)
            if (name, int(prefix), int(count)) != key:
                raise ValueError(row)
            rows.append(numbers)
        a, b = prior["heap_rows"]("\n".join(rows), 14)
        yield "copies", key, [y-x for x, y in zip(a, b, strict=True)]


def summarize(rows, require_no_growth=True):
    groups = defaultdict(list)
    for op, key, change in rows:
        groups[op].append((key, change))
    for op, changes in groups.items():
        print(op, len(changes), "cases")
        for i, name in enumerate(columns):
            values = [delta[i] for _, delta in changes]
            print(name, sum(v < 0 for v in values), "lower", sum(v > 0 for v in values),
                  "higher, delta range", min(values), max(values))
            if require_no_growth and name not in ("usable", "retained") and max(values) > 0:
                raise ValueError((op, name, changes[values.index(max(values))]))


def check(root):
    first, repeat = (root / phase / "sparse" for phase in ("first", "repeat"))
    for name in ("base.heap", "fast.heap"):
        if (first / name).read_bytes() != (repeat / name).read_bytes():
            raise ValueError(f"{name} differs between builds")
    summarize(prior["differences"](first))
    summarize(prior["differences"](repeat))
    summarize(prior["differences"](repeat, True))
    summarize(copies(root / "fused"))


if __name__ == "__main__":
    dest = Path(sys.argv[1])
    if sys.argv[2:] == ["capture"]:
        for phase in ("first", "repeat"):
            d = dest / phase
            prior["capture"](d / "sparse", d / "parse/bytes",
                             dest / "ownership" if phase == "repeat" else None)
    elif sys.argv[2:] == ["initial"]:
        summarize(copies(dest / "fused"), False)
        sys.exit(0)
    elif sys.argv[2:]:
        sys.exit("usage: memory.py DIRECTORY [capture|initial]")
    check(dest)
