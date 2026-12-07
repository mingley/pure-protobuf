"""Collect paired public parse runs on one Linux CPU, including the allocation meter."""
import argparse
import csv
import os
from pathlib import Path
import subprocess

SHAPES = ("scalars", "required", "nested")
MODES = ("strict", "partial")

def run(exe, *args):
    return subprocess.check_output([exe, *map(str, args)], text=True).strip()

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--cpu", type=int, required=True)
    p.add_argument("--binary", type=Path, required=True)
    p.add_argument("--meter", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--reverse", action="store_true")
    a = p.parse_args()
    os.sched_setaffinity(0, {a.cpu})
    a.output.mkdir()
    run(a.binary, "verify")
    run(a.meter, "verify")
    with (a.output/"counts.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("shape", "mode", "n", "requests", "bytes", "frees", "digest"))
        for shape in SHAPES:
            for mode in MODES:
                for n in (256, 512):
                    w.writerow([shape, mode, *run(a.meter, mode, shape, n).split(",")])
    stats = Path("/sys/fs/cgroup/cpu.stat")
    (a.output/"cgroup-before.txt").write_text(stats.read_text())
    with (a.output/"cpu.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(("block", "shape", "order", "mode", "n", "cpu_ns", "wall_ns", "digest"))
        for block in range(12):
            for pos in range(len(SHAPES)):
                shape_id = (pos + block + int(a.reverse)) % len(SHAPES)
                shape = SHAPES[shape_id]
                modes = MODES if (block + shape_id + int(a.reverse)) % 2 == 0 else MODES[::-1]
                for order, mode in enumerate(modes):
                    w.writerow([block, shape, order, mode, *run(a.binary, mode, shape, 200_000).split(",")])
    (a.output/"cgroup-after.txt").write_text(stats.read_text())

if __name__ == "__main__":
    main()
