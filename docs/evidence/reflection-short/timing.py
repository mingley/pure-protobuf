"""Pin the parent to one CPU. All children inherit the same CPU affinity."""
from collections import Counter
import gzip
import json
import os
from pathlib import Path
from subprocess import check_output

SIDES = ("old", "grouped", "current", "peer", "size", "emit", "peer-old", "peer-grouped")


def orders():
    # Three balanced Latin squares. Each eight-round block uses every ordered
    # within-round neighbor once and every position once for each executable.
    for labels in ("01234567", "25174063", "54720631"):
        rows = [tuple(SIDES[int(labels[(start + i) % 8])] for i in (0, 1, -1, 2, -2, 3, -3, 4))
                for start in (0, 4, 1, 5, 2, 6, 3, 7)]
        assert all(set(column) == set(SIDES) for column in zip(*rows, strict=True))
        assert len(Counter(pair for row in rows for pair in zip(row, row[1:]))) == 56
        yield from rows


def sample(label, debug):
    side = "peer" if label.startswith("peer") else "native"
    binary = label.removeprefix("peer-") if label != "peer" else "current"
    output = check_output([f"./{binary}.{debug}", side, "time"], text=True)
    rows = {}
    for line in output.splitlines():
        key, *items = line.split()
        assert key not in rows
        rows[key] = list(map(int, items))
    assert len(rows) == 117
    return rows


if __name__ == "__main__":
    assert len(os.sched_getaffinity(0)) == 1, "use taskset -c CPU"
    runs = []
    for i, order in enumerate(orders()):
        # Adjacent rounds reverse both process and build order.
        for debug in ((1, 0) if i % 2 == 0 else (0, 1)):
            runs.append([debug, {name: sample(name, debug) for name in order}])
        print("round", i + 1, "of 24", flush=True)
    Path("samples.json.gz").write_bytes(gzip.compress(json.dumps(runs).encode(), mtime=0))
