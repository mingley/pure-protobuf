"""Capture two independent batches for every C++ clone shape."""
import csv
from pathlib import Path
import subprocess
import sys

peer = str(Path(sys.argv[1]).resolve())
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["case", "operations", "allocation_requests", "requested_bytes", "frees"])
for shape in ["empty", "scalars", "name", "name8", "node4"]:
    batches = []
    for n in [256, 512]:
        counts = list(map(int, subprocess.check_output([peer, shape, str(n)], text=True).split(",")))
        assert len(counts) == 3 and counts[0] > 0 and counts[0] == counts[2], counts
        writer.writerow([shape, n, *counts])
        batches.append(counts)
    assert [2 * x for x in batches[0]] == batches[1], (shape, batches)
