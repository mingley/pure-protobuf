"""Paired process-CPU and wall clocks for the public reflection consumers."""
import argparse
import csv
import gzip
import json
from pathlib import Path
import subprocess


ARMS = (("base", "native"), ("candidate", "native"), ("base", "peer"), ("candidate", "peer"))
CPU_STAT = Path("/sys/fs/cgroup/cpu.stat")


def arm_order(capture, block):
    offset = block % len(ARMS)
    arms = ARMS[offset:] + ARMS[:offset]
    return arms[::-1] if bool(block // len(ARMS)) != bool(capture) else arms


def run_suite(root, cpu, job, rotation):
    suite, suffix, descriptor, expected, variant, backend = job
    binary = root / "bin" / f"{variant}{suffix}"
    parser_backend = "native-unpooled" if suite == "poolless-shapes" and backend == "native" else backend
    lines = subprocess.check_output(
        ["taskset", "-c", str(cpu), binary, descriptor, parser_backend, str(rotation)], text=True
    ).splitlines()
    if len(lines) != expected:
        raise RuntimeError(f"{suite}/{variant}/{backend} returned {len(lines)} cases")
    rows = [line.split(",") for line in lines]
    if suite == "poolless-shapes":
        for row in rows:
            row[1] = "unpooled-" + row[1]
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("study", type=Path, help="study directory produced by prepare.py")
    parser.add_argument("--cpu", type=int, default=4)
    args = parser.parse_args()
    root = args.study.resolve()
    suites = [
        ("profile", "", root.parent / "probe/person.fds", 10),
        ("shapes", "-shapes", root.parent / "shapes.fds", 8),
    ]
    if root.name != "dense-prefix":
        suites.append(("empty", "-empty", root / "empty.fds", 4))
    if root.name == "poolless-empty":
        suites.append(("poolless-shapes", "-shapes", root.parent / "shapes.fds", 8))
    host = {}
    with gzip.open(root / "raw/timings.csv.gz", "wt") as output:
        writer = csv.writer(output, lineterminator="\n")
        writer.writerow(("capture", "suite", "block", "position", "build", "backend", "casepos", "case", "iters", "cpu_ns", "wall_ns"))
        for capture in range(2):
            before = CPU_STAT.read_text()
            for block in range(8):
                first = (capture + block) % len(suites)
                for suite in suites[first:] + suites[:first]:
                    for position, (variant, backend) in enumerate(arm_order(capture, block)):
                        rows = run_suite(root, args.cpu, (*suite, variant, backend), capture + block)
                        for row in rows:
                            writer.writerow((capture, suite[0], block, position, variant, backend, *row))
            host[capture] = {"before": before, "after": CPU_STAT.read_text()}
            print(f"Finished capture {capture + 1}", flush=True)
    (root / "raw/cgroup.json").write_text(json.dumps(host, indent=2) + "\n")


if __name__ == "__main__":
    main()
