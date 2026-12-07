#!/usr/bin/env python3
"""Time the prepared public consumers on one Linux CPU and keep every observation."""
import argparse
import csv
import gzip
import json
import subprocess
from pathlib import Path

ORDER = (("base", "pbrs"), ("candidate", "pbrs"), ("base", "prost"), ("candidate", "prost"))
STAGES = ("case", "wire_bytes", "wire_fnv1a", "checksum", "iterations", "cpu_ns", "wall_ns",
          "allocation_calls", "requested_bytes", "instrumented")


def capture(writer, binaries, experiment, name, cpu, iters, blocks):
    layout = name in ("ordered", "swapped")
    invert = name in ("separate-2", "swapped")
    for block in range(blocks):
        shift = block % len(ORDER)
        sequence = ORDER[shift:] + ORDER[:shift]
        if bool(block // len(ORDER) % 2) != invert:
            sequence = sequence[::-1]
        for position, (variant, backend) in enumerate(sequence):
            if layout:
                other = (variant == "candidate") != (name == "swapped")
                command = [binaries / f"{experiment}-{name}", backend, str(iters), "other" if other else "native"]
            else:
                arm = "base" if variant == "base" else experiment
                suffix = "counts" if name == "allocations" else "time"
                command = [binaries / f"{arm}-{suffix}", backend, str(iters)]
            lines = subprocess.check_output(["taskset", "-c", str(cpu), *command], text=True).splitlines()
            assert len(lines) == 22
            for line in lines:
                fields = line.split("\t")
                assert len(fields) == len(STAGES)
                writer.writerow((experiment, name, block, position, variant, backend, *fields))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--experiment", choices=("final", "reuse", "transient"), default="final")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    specifications = [("allocations", 1000, 1), ("separate-1", 20000, 8), ("separate-2", 20000, 8)]
    if args.experiment != "reuse":
        specifications += [("ordered", 30000, 8), ("swapped", 30000, 8)]
    clocks = {}
    stats = Path("/sys/fs/cgroup/cpu.stat")
    with gzip.open(args.output, "xt") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(("experiment", "capture", "block", "position", "variant", "backend", *STAGES))
        for name, iters, blocks in specifications:
            before = stats.read_text() if stats.exists() else None
            capture(writer, args.work.resolve() / "bin", args.experiment, name, args.cpu, iters, blocks)
            clocks[name] = {"before": before, "after": stats.read_text() if stats.exists() else None}
            print(args.experiment, name, flush=True)
    args.output.with_suffix(".cpu.json").write_text(json.dumps(clocks, indent=2) + "\n")


if __name__ == "__main__":
    main()
