"""Repeat owned and reused writes across the four existing linker placements."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
from statistics import median
from subprocess import check_output

from placements import BUILDS, OFFSETS, executable

CASES = [(op, width) for op in ("owned", "reused") for width in range(1, 11)]


def blocks(cpus):
    if len(cpus) != 3:
        raise ValueError("expected three CPUs")
    for cpu in cpus:
        for i in range(4):
            for op, width in CASES[i:] + CASES[:i]:
                for j, offset in enumerate(OFFSETS[i:] + OFFSETS[:i]):
                    order = BUILDS if (j + width) % 2 == 0 else BUILDS[::-1]
                    yield cpu, op, width, offset, order


def fingerprints():
    paths = (executable(p, o) for p in BUILDS for o in OFFSETS)
    return {str(f): sha256(f.read_bytes()).hexdigest() for f in paths}


def capture():
    cpus = sorted(os.sched_getaffinity(0))[-3:]
    hashes = fingerprints()
    rows = []
    for cpu, op, width, offset, order in blocks(cpus):
        os.sched_setaffinity(0, {cpu})
        value = -1 if width == 10 else (1 << (7 * width)) - 1
        times = {p: int(check_output([executable(p, offset), str(value), op])) for p in order}
        rows.append([cpu, op, width, offset, times])
    if hashes != fingerprints():
        raise ValueError("executables changed during capture")
    return dict(binaries=hashes, rows=rows)


def report(data):
    rows = data["rows"]
    if set(data["binaries"]) != {str(executable(p, o)) for p in BUILDS for o in OFFSETS}:
        raise ValueError("unexpected binaries")
    if any(not re.fullmatch("[0-9a-f]{64}", h) for h in data["binaries"].values()):
        raise ValueError("invalid binary fingerprint")
    cpus = sorted({r[0] for r in rows})
    for row, (*keys, order) in zip(rows, blocks(cpus), strict=True):
        if row[:4] != keys or tuple(row[4]) != order or min(row[4].values()) <= 0:
            raise ValueError("bad sample or order")
    print("Wall ns before and after, wins in all pairs and by linker offset")
    for op, width in CASES:
        pairs = [(o, t) for _, name, w, o, t in rows if name == op and w == width]
        ns = [median(t[p] / 600_000 for _, t in pairs) for p in BUILDS]
        wins = [sum(t["base"] > t["candidate"] for n, t in pairs if n == o) for o in OFFSETS]
        print(op, width, *(f"{t:.2f}" for t in ns), sum(wins), "of", len(pairs), "|", *wins)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("output.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads(Path(__file__).with_suffix(".json").read_text())
    report(data)
