"""Validate two generations of 1,024-slot clones, including the rejected version."""
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CASES = [(width, offset) for width in (1, 2, 3, 5, 7, 8, 9, 11, 16, 32) for offset in range(width)]


def read(path):
    for key, line in zip(CASES, path.read_text().splitlines(), strict=True):
        width, offset, *stats = map(int, line.split())
        if key != (width, offset) or len(stats) != 14:
            raise ValueError(f"{path} case {key}")
        for start in (0, 7):
            requests, total, live, usable, cleared, left, peak = stats[start:start+7]
            if not (0 < requests <= total and cleared == live == peak == total
                    and total <= usable and cleared <= left <= usable):
                raise ValueError(f"{path} heap {key}")
        yield stats


def main():
    prior, initial, final = (list(read(ROOT / (name+".txt"))) for name in ("prior", "initial", "final"))
    for key, old, new in zip(CASES, prior, final, strict=True):
        if any(a > b for a, b in zip(new, old, strict=True)):
            raise ValueError(f"larger copy at {key}")
        for arm in (old, new):
            if any(arm[i] != arm[i+7] for i in (0, 1, 2, 4, 6)):
                raise ValueError(f"copy of a copy at {key}")
    for key in ((1, 0), (2, 0), (2, 1)):
        i = CASES.index(key)
        print(key, *(f"{v[i][0]} → {v[i][7]}" for v in (prior, initial, final)))
    print(len(CASES), "cases")
    for rows in (initial, final):
        print("more requests on second copy", sum(r[0] < r[7] for r in rows))
        print("second copy beats prior", sum(r[7] < old[7] for r, old in zip(rows, prior, strict=True)))


if __name__ == "__main__":
    main()
