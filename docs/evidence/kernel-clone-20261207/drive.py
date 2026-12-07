"""Alternate matched compiled deep-copy consumers on one CPU and retain every trial."""
import argparse
import csv
import os
from pathlib import Path
import subprocess

STAGES = {"empty": 180_000, "scalars": 120_000, "name": 80_000, "name8": 48_000, "node4": 62_000}
ARMS = ["base", "candidate", "upb", "cpp"]

def run(executables, output, cpu, blocks):
    os.sched_setaffinity(0, {cpu})
    for arm in ARMS:
        verify = "--verify" if arm == "cpp" else "verify"
        subprocess.run([executables[arm], verify], check=True, stdout=subprocess.DEVNULL)
    with output.open("x", newline="") as handle:
        writer = csv.writer(handle, lineterminator="\n")
        writer.writerow(["block", "stage_position", "arm_position", "stage", "arm", "iterations", "cpu_ns", "wall_ns"])
        for block in range(blocks):
            cases = list(STAGES)
            start = block % len(cases)
            for position, stage in enumerate(cases[start:] + cases[:start]):
                iterations = STAGES[stage]
                shift = (block + list(STAGES).index(stage)) % len(ARMS)
                arms = ARMS[shift:] + ARMS[:shift]
                if (block // len(ARMS)) % 2:
                    arms.reverse()
                for arm_position, arm in enumerate(arms):
                    result = subprocess.check_output([executables[arm], stage, str(iterations)], text=True).strip().split(",")
                    if arm == "cpp":
                        name, count, wall_ns, cpu_ns = result
                        assert name == stage and int(count) == iterations
                    else:
                        cpu_ns, wall_ns = result
                    assert int(cpu_ns) > 0 and int(wall_ns) > 0
                    writer.writerow([block, position, arm_position, stage, arm, iterations, cpu_ns, wall_ns])
                    handle.flush()

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arm in ARMS:
        parser.add_argument("--" + arm, type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--cpu", type=int, required=True)
    parser.add_argument("--blocks", type=int, default=16)
    args = parser.parse_args()
    run({arm: getattr(args, arm).resolve() for arm in ARMS}, args.output, args.cpu, args.blocks)
