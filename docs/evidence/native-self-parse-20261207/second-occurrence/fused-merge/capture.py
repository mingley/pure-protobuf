"""Recheck the archived fused-merge experiment with the 30-case generated consumer."""
import argparse
import csv
import gzip
import json
from pathlib import Path
import subprocess
import sys

SELF_PARSE = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(SELF_PARSE))
from capture import ORDER, STAGES


def measure(work, destination, cpu):
    stats = Path("/sys/fs/cgroup/cpu.stat")
    host = {}
    with gzip.open(destination, "xt") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(("experiment", "capture", "block", "position", "variant", "backend", *STAGES))
        for capture in ("allocations", "separate-1", "separate-2"):
            counting = capture == "allocations"
            iterations = 1000 if counting else 20000
            before = stats.read_text()
            for block in range(1 if counting else 8):
                shift = block % len(ORDER)
                arms = ORDER[shift:] + ORDER[:shift]
                if (block >= len(ORDER)) != (capture == "separate-2"):
                    arms = arms[::-1]
                for position, (variant, backend) in enumerate(arms):
                    suffix = "counts" if counting else "time"
                    executable = work / f"bin/{variant}-{suffix}"
                    args = ["taskset", "-c", str(cpu), str(executable), backend, str(iterations)]
                    lines = subprocess.check_output(args, text=True).splitlines()
                    if len(lines) != 30:
                        raise ValueError(f"expected 30 cases, got {len(lines)}")
                    for line in lines:
                        values = line.split("\t")
                        if len(values) != len(STAGES):
                            raise ValueError(line)
                        writer.writerow(("final", capture, block, position, variant, backend, *values))
            host[capture] = {"before": before, "after": stats.read_text()}
    destination.with_suffix(".json").write_text(json.dumps(host, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpu", type=int, default=4)
    args = parser.parse_args()
    measure(args.work.resolve(), args.output, args.cpu)
