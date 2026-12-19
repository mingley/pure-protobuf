"""Measure live Rust allocations for a batch of independent generated owners."""
import csv
from pathlib import Path
from runpy import run_path
import subprocess
import sys


def main(root):
    inputs = run_path("bench/kernel/compare.py")["record_inputs"]
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["case", "role", "count", "owner_size", "parsed_bytes", "mutable_bytes", "dropped_bytes"])
    for name, op, _, (schema, _, path, _) in inputs():
        if op != "parse":
            continue
        for n in (1, 128):
            for role in ("base", "current"):
                command = [root / f"records-{role}-alloc", schema, "hold", path, str(n)]
                a, b = [subprocess.check_output(command, text=True) for _ in range(2)]
                if a != b:
                    raise ValueError(f"unstable allocation sample for {name} {role}")
                size, parsed, mutable, dropped = map(int, a.split())
                if size <= 0 or min(parsed, mutable) < 0 or dropped != 0:
                    raise ValueError(f"unexpected owner accounting for {name} {role}: {a}")
                out.writerow([name, role, n, size, parsed, mutable, dropped])


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
