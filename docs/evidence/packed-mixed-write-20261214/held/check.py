"""Compare the rejected reservation strategies with the same local baseline."""
import gzip
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def read(path):
    with gzip.open(path) as f:
        return json.load(f)


def measurements(row):
    (small, large), (a, b) = row
    assert large == [2 * size for size in small] and b > a > 0
    return (b - a) / 500, small[0] / 500, small[1] / 500


base = read(HERE.parent / "old/work.json.gz")
before = dict(base["rows"])
before.update(read(HERE.parent / "controls/old/work.json.gz")["rows"])
for path in sorted(HERE.glob("*.json.gz")):
    data = read(path)
    assert data["base"] == base["base"] and len(data["rows"]) == 81
    print(path.name, "instructions, allocation requests, bytes")
    for key, row in data["rows"].items():
        old = measurements(before[key])
        new = measurements(row)
        if key == "sharelatefirst9/pbrs/rpc" or any(b > a * 1.01 for a, b in zip(old, new)):
            print(key, old, "->", new, f"{100 * (new[0] / old[0] - 1):+.2f}%")
