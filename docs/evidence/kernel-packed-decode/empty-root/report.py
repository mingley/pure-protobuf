"""Join the two kernel profiles and the independent allocation counts by input."""
from pathlib import Path
import sys


def load(path, size):
    rows = [line.split() for line in path.read_text().splitlines()]
    data = {name: values for name, *values in rows}
    if len(data) != len(rows) or len(rows) != size:
        raise ValueError(f"missing or duplicated input in {path}")
    return data


def heap(path):
    result = {}
    for name, values in load(path, 72).items():
        requests, size, frees = map(int, values)
        if requests < frees or min(requests, size, frees) < 0 or any(x % 4 for x in (requests, size, frees)):
            raise ValueError(f"unmatched heap counts for {name}")
        result[name] = requests // 4, size // 4, frees // 4
    return result


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    a, b = [heap(directory / f"{arm}.heap") for arm in ("base", "fast")]
    u, v = [load(directory / f"{arm}.txt", 8) for arm in ("base", "fast")]
    if a.keys() != b.keys() or u.keys() != v.keys() or not u.keys() <= a.keys():
        raise ValueError("unmatched inputs")
    print("input", "requests", "bytes", "frees", "trial_requests", "trial_bytes", "trial_frees", "Ir", "trial_Ir", sep="\t")
    for key in sorted(a):
        print(key, *a[key], *b[key], *u.get(key, ["-"]), *v.get(key, ["-"]), sep="\t")
