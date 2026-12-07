import argparse
import csv
import io
from pathlib import Path
import subprocess
import sys

parser = argparse.ArgumentParser(description="Pair CPU-time batches for two generated consumers and a direct C implementation.")
parser.add_argument("baseline", type=Path)
parser.add_argument("candidate", type=Path)
parser.add_argument("cpu")
parser.add_argument("output", type=Path)
parser.add_argument("--reverse", action="store_true")
args = parser.parse_args()

def cgroup():
    path = Path("/sys/fs/cgroup/cpu.stat")
    return dict(line.split() for line in path.read_text().splitlines()) if path.exists() else {}

initial = cgroup()
with args.output.open("x", newline="") as out:
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["pair", "slot", "backend", "position", "stage", "iterations", "cpu_ns"])
    for pair in range(8):
        order = ["baseline", "upb", "candidate"]
        if bool(pair % 2) != args.reverse:
            order.reverse()
        for slot, name in enumerate(order):
            exe = args.candidate if name == "candidate" else args.baseline
            mode = "c" if name == "upb" else "rust"
            subprocess_output = subprocess.check_output(
                ["taskset", "-c", args.cpu, str(exe.resolve()), mode, str(pair)], text=True)
            samples = list(csv.reader(io.StringIO(subprocess_output)))
            assert len(samples) == 9
            for row in samples:
                writer.writerow([pair, slot, name, *row])
last = cgroup()
for key in ("nr_periods", "nr_throttled", "throttled_usec"):
    if key in initial:
        print(key, initial[key], last[key], file=sys.stderr)
