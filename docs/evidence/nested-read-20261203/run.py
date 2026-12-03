import csv
import os
from pathlib import Path
import subprocess
import sys

dest = Path(sys.argv[1])
names = ("base", "candidate", "candidate", "base")
cpu = int(sys.argv[2])
os.sched_setaffinity(0, {cpu})
with dest.open("w") as out:
    writer = csv.writer(out, lineterminator="\n")
    for run, variant in enumerate(names):
        binary = Path(sys.argv[3]) / variant
        rows = list(csv.reader(subprocess.check_output([binary], text=True).splitlines()))
        if run == 0:
            writer.writerow(["run", "variant", *rows[0]])
        for row in rows[1:]:
            writer.writerow([run, variant, *row])
        out.flush()
