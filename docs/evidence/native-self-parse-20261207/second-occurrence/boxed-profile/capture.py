"""Measure the two production field profiles and Prost in a common executable."""
import argparse
import csv
import gzip
import itertools
import json
from pathlib import Path
import subprocess

ARMS = ("default", "boxed", "prost")
FIELDS = ("case", "iterations", "cpu_ns", "wall_ns", "allocation_calls", "requested_bytes", "wire_fnv1a")
STATS = Path("/sys/fs/cgroup/cpu.stat")


def capture(bin_dir, output, cpu, iterations):
    orders = list(itertools.permutations(ARMS))
    host = {"cpu": cpu, "iterations": iterations, "cpu_max": Path("/sys/fs/cgroup/cpu.max").read_text().strip()}
    with gzip.open(output, "wt") as stream:
        writer = csv.writer(stream, delimiter="\t", lineterminator="\n")
        writer.writerow(("capture", "block", "position", "backend", *FIELDS))
        for label in ("timing-1", "timing-2", "allocations"):
            counting = label == "allocations"
            binary = bin_dir / ("boxed-compare-counts" if counting else "boxed-compare-time")
            sequences = orders if label == "timing-1" else list(reversed(orders))
            if counting:
                sequences = [ARMS, ARMS[::-1]]
            before = STATS.read_text()
            for block, sequence in enumerate(sequences):
                num_runs = (2560 << block) if counting else iterations
                for position, backend in enumerate(sequence):
                    command = ["taskset", "-c", str(cpu), str(binary), backend, str(block), str(num_runs)]
                    lines = subprocess.check_output(command, text=True).splitlines()
                    expected_count = 36 if backend == "prost" else 44
                    if len(lines) != expected_count:
                        raise ValueError(f"{backend}: expected {expected_count} cases, got {len(lines)}")
                    for line in lines:
                        fields = line.split(",")
                        if len(fields) != len(FIELDS):
                            raise ValueError(line)
                        writer.writerow((label, block, position, backend, *fields))
            host[label] = {"before": before, "after": STATS.read_text()}
            print(label, flush=True)
    output.with_suffix(".json").write_text(json.dumps(host, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--iterations", type=int, default=18000)
    arguments = parser.parse_args()
    capture(arguments.bin_dir.resolve(), arguments.output, arguments.cpu, arguments.iterations)
