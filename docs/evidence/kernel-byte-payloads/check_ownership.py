"""Verify the extra generated split and arena fusion controls."""
from itertools import product
from pathlib import Path
import sys


def check(d):
    cases = "b1-0 b2-0 b16-0 b1-8 b2-8 b3-8 b8-8 labels1 s1-12 b1024-8 labels16 unique1024"
    expected = product(cases.split(), (1, 2, 4, 8, 64, 256))
    donors = [(d / f"{arm}.heap").read_text().splitlines() for arm in ("base", "fast")]
    changes = []
    for (name, n), earlier, now in zip(expected, *donors, strict=True):
        values = []
        for line in (earlier, now):
            key, count, *fields = line.split()
            requests, total, live, usable, cleared, after, peak = map(int, fields)
            if (key, int(count)) != (name, n) or not (
                requests > 0 and 0 < cleared <= live <= peak <= total
                and live <= usable and cleared <= after <= usable
            ):
                raise ValueError(line)
            values.append(list(map(int, fields)))
        changes.append([b-a for a, b in zip(*values, strict=True)])
    for label, diff in zip("requests total live usable cleared after peak".split(),
                           zip(*changes, strict=True), strict=True):
        print(label, sum(x < 0 for x in diff), "lower,", sum(x > 0 for x in diff),
              "higher, delta range", min(diff), max(diff))
    sys.path.insert(0, "docs/evidence/kernel-packed")
    from cases import WIDTHS
    split = (d / "split.txt").read_text().splitlines()
    expected = ((f, n, m) for f in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                for m in (1, 4, n))
    for key, row in zip(expected, split, strict=True):
        f, n, m, a, b, c, x, y, z = map(int, row.split())
        if (f, n, m) != key or min(a, b, c) <= 0 or (a, b, c) != (x, y, z):
            raise ValueError(row)
    print(len(split), "split controls with identical allocation traffic")


if __name__ == "__main__":
    check(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent / "ownership")
