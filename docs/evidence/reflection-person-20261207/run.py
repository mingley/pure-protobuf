"""Run six counterbalanced blocks. Each peer/operation gets a fresh process."""
import csv
import itertools
import subprocess
import sys


binary, descriptor = sys.argv[1:]
subprocess.run([binary, descriptor, "both", "verify"], check=True)
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["block", "position", "operation", "peer", "iterations", "elapsed_ns"])
for block, operations in enumerate(itertools.permutations(("repeat-pool", "read", "edit")), 1):
    peers = ("pbrs", "prost-reflect") if block % 2 else ("prost-reflect", "pbrs")
    operations = ("first-pool", *operations) if block % 2 else (*operations, "first-pool")
    for position, op in enumerate(operations, 1):
        for peer in peers:
            result = subprocess.check_output([binary, descriptor, peer, op], text=True)
            n, elapsed = map(int, result.split())
            writer.writerow([block, position, op, peer, n, elapsed])
