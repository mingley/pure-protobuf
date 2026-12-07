"""Run one release-binary subprocess per element of eight alternating pairs."""
import csv
import subprocess
import sys

binary = sys.argv[1]
subprocess.run([binary, "verify"], check=True)
writer = csv.writer(sys.stdout, lineterminator="\n")
writer.writerow(["pair", "slot", "peer", "iterations", "cpu_ns", "wall_ns", "digest"])
for pair in range(8):
    peers = ("pbrs", "cpp") if pair % 2 == 0 else ("cpp", "pbrs")
    for slot, peer in enumerate(peers):
        result = subprocess.check_output([binary, peer], text=True).strip().split(",")
        assert len(result) == 4 and int(result[0]) == 600000
        writer.writerow([pair + 1, slot + 1, peer, *map(int, result)])
