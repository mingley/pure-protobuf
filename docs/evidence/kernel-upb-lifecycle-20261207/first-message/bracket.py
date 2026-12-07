"""Recheck two prespecified fixtures with both candidate-relative and A/A pairs."""
import argparse
import csv
import io
import os
from pathlib import Path
import subprocess
import sys

parser = argparse.ArgumentParser()
parser.add_argument("baseline", type=Path)
parser.add_argument("candidate", type=Path)
parser.add_argument("cpu")
parser.add_argument("results", type=Path)
args = parser.parse_args()
images = args.results.parent / "bracket-images"
images.mkdir(exist_ok=False)

def cpu_stat():
    file = Path("/sys/fs/cgroup/cpu.stat")
    return dict(x.split() for x in file.read_text().splitlines()) if file.exists() else {}

before = cpu_stat()
with args.results.open("x", newline="") as out:
    write = csv.writer(out, lineterminator="\n")
    write.writerow(["block", "slot", "alias", "backend", "position", "stage", "iterations", "cpu_ns"])
    for block in range(16):
        order = ["upb", "baseline1", "candidate", "baseline2"]
        if block % 2: order.reverse()
        for slot, backend in enumerate(order):
            # All four names have the same length. Each role uses all four names.
            alias = (slot + block // 2) % 4
            exe = images / f"image-{alias}"
            exe.unlink(missing_ok=True)
            exe.symlink_to((args.candidate if backend == "candidate" else args.baseline).resolve())
            mode = "c" if backend == "upb" else "rust"
            data = subprocess.check_output(["taskset", "-c", args.cpu, str(exe.absolute()), mode, str(block)], text=True)
            rows = list(csv.reader(io.StringIO(data)))
            assert len(rows) == 9
            for row in rows:
                write.writerow([block, slot, alias, backend, *row])
after = cpu_stat()
for field in ("nr_periods", "nr_throttled", "throttled_usec"):
    if field in before: print(field, before[field], after[field], file=sys.stderr)
