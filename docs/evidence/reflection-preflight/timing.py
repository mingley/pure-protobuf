"""Measure paired processes on one logical CPU, rotating order within each block."""
import gzip
import json
import os
from pathlib import Path
from subprocess import check_output

SIDES = ("current", "nested", "access", "peer")


def orders():
    # Each executable occupies every position once per block and each ordered
    # pair of neighbors occurs once. Relabel the square between blocks.
    for labels in ("0123", "2130", "3012"):
        rows = [tuple(SIDES[int(labels[(start + i) % 4])] for i in (0, 1, -1, 2))
                for start in (0, 2, 1, 3)]
        assert all(set(column) == set(SIDES) for column in zip(*rows, strict=True))
        assert len({pair for row in rows for pair in zip(row, row[1:])}) == 12
        yield from rows


def sample(label, debug):
    binary, side = ("current", "peer") if label == "peer" else (label, "native")
    output = check_output([f"./{binary}.{debug}", side, "time"], text=True)
    rows = {}
    for line in output.splitlines():
        key, *items = line.split()
        assert key not in rows
        rows[key] = list(map(int, items))
    assert len(rows) == 156
    return rows


if __name__ == "__main__":
    import sys
    debug, = sys.argv[1:]
    assert debug in ("0", "1")
    assert len(os.sched_getaffinity(0)) == 1, "use taskset -c CPU"
    runs = []
    for i, order in enumerate(orders()):
        runs.append({name: sample(name, debug) for name in order})
        print("round", i + 1, "of 12", flush=True)
    Path(f"samples-{debug}.json.gz").write_bytes(gzip.compress(json.dumps(runs).encode(), mtime=0))
