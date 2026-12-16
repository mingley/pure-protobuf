from pathlib import Path
from statistics import median
import sys

from timing import read


def report(folder):
    controls = [read(folder / name, False)
                for name in ("timing.jsonl", "second.jsonl", "repeat.jsonl")]
    for key in sorted(controls[0]):
        def paired(rows, i):
            return median(r["final"][i] / r["base"][i] for r in rows)
        def medians(rows, i):
            return tuple(median(r[k][i] for r in rows) for k in ("base", "sham", "final"))
        values = [medians(rows[key], 1) for rows in controls]
        if key[1] == "write" or any(t > 1.01 * b for b, _, t in values):
            print(*key, "p50", *values, "p99", *(medians(rows[key], 2) for rows in controls),
                  "paired timer CPU trial / stock", *(round(paired(rows[key], 0), 4) for rows in controls))


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
