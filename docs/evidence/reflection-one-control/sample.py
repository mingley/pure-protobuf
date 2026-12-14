"""Repeat the one-integer comparison with balanced process and input orders."""
import gzip
import json
import os
from pathlib import Path
import subprocess
import sys


CLIENTS = ("original", "full", "solo", "minimal")
SIDES = ("base", "trial", "repeat", "peer")
KEYS = ("one/reuse", "words-9/length", "double-9/length", "words/length", "double/length")
SIZES = dict(zip(KEYS, (3, 38, 74, 1027, 2051), strict=True))


def args(client, side, debug, mode):
    program = "filter" if client in ("full", "solo") else client
    # Run exactly the same executable for both baseline measurements.
    variant = "trial" if side == "trial" else "base"
    name = f"./{program}-{variant}.{debug}"
    if mode == "alloc":
        name += ".alloc"
    return [name, "peer" if side == "peer" else "native", mode] + (["one"] if client == "solo" else [])


def select(client, output):
    keys = KEYS[:1] if client == "solo" else KEYS
    parsed = {}
    for line in output.splitlines():
        key, *values = line.split()
        assert key not in parsed
        parsed[key] = list(map(int, values))
    assert len(parsed) == {"solo": 3, "minimal": 5}.get(client, 156)
    return {key: parsed[key] for key in keys}


def orders():
    # Every executable occupies each position once per block. Each distinct
    # ordered pair is adjacent once. The two baseline labels are independent runs.
    for labels in ("0123", "2130", "3012"):
        for start in (0, 2, 1, 3):
            yield tuple(SIDES[int(labels[(start + i) % 4])] for i in (0, 1, -1, 2))


def collect():
    assert len(os.sched_getaffinity(0)) == 1
    cases = [(client, d) for client in CLIENTS for d in ("0", "1")]
    data = {f"{client}.{d}": [] for client, d in cases}
    for index, order in enumerate(orders()):
        # Alternate which build runs first. Rotate the starting consumer.
        rotated = cases[2 * (index % 4):] + cases[:2 * (index % 4)]
        for client, debug in rotated[::1 if index % 2 == 0 else -1]:
            row = {}
            for side in order:
                output = subprocess.check_output(args(client, side, debug, "time"), text=True)
                row[side] = select(client, output)
            data[f"{client}.{debug}"].append(row)
        print("completed round", index + 1, flush=True)
    Path("samples.json.gz").write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 1:
        sys.exit("usage: taskset -c CPU python3 -B sample.py")
    collect()
