"""Check both slice and shared eager children for changes in allocation costs."""
from itertools import product
from pathlib import Path
import sys


def load(path):
    values = {}
    expected = product((23, 25, 27), (25, 30, 80), (1, 2, 4, 8), ("slice", "shared"))
    for key, line in zip(expected, path.read_text().splitlines(), strict=True):
        parent, label, n, wire, calls, size, ops = map(int, line.split())
        if ((parent, label, n) != key[:3] or min(wire, calls, size) <= 0
                or ops != 256 or calls % ops or size % ops):
            raise ValueError(f"invalid {key}: {line}")
        values[key] = (wire, calls // ops, size // ops)
    return values


def compare(base, trial):
    changed = higher = 0
    for key in base:
        wire, calls, size = base[key]
        length, new_calls, new_size = trial[key]
        if wire != length:
            raise ValueError(f"input changed {key}")
        if calls != new_calls or size != new_size:
            changed += 1
            print(*key, wire, calls, new_calls, size, new_size)
        higher += new_calls > calls or new_size > size
    print(f"{len(base)} cases, {changed} changed, {higher} higher in requests or bytes")


if __name__ == "__main__":
    compare(*[load(Path(p)) for p in sys.argv[1:]])
