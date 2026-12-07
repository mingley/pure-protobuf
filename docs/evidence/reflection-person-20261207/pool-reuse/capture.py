"""Time the public parse routes and peer with balanced binary/route ordering."""
import argparse
import csv
import gzip
import json
from pathlib import Path
import subprocess

ROUTES = ("descriptor", "pool", "foreign", "peer")
BUILDS = ("base", "candidate")
ARMS = tuple((build, route) for route in ROUTES for build in BUILDS)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binaries", required=True, type=Path)
    cli.add_argument("--fds", required=True, type=Path)
    cli.add_argument("--out", required=True, type=Path)
    cli.add_argument("--cpu", required=True, type=int)
    args = cli.parse_args()
    cgroup = Path("/sys/fs/cgroup/cpu.stat")
    metadata = {}
    with gzip.open(args.out, mode="wt") as stream:
        records = csv.writer(stream, lineterminator="\n")
        records.writerow(("capture", "block", "position", "build", "route", "casepos", "case", "iterations", "cpu_ns", "wall_ns"))
        for capture in range(2):
            before = cgroup.read_text()
            for block in range(len(ARMS)):
                arms = ARMS[block:] + ARMS[:block]
                if capture:
                    arms = arms[::-1]
                for position, (build, route) in enumerate(arms):
                    command = ["taskset", "-c", str(args.cpu), args.binaries / build, args.fds, route, str(block + capture)]
                    lines = subprocess.check_output(command, text=True).splitlines()
                    assert len(lines) == 8
                    for line in lines:
                        records.writerow((capture, block, position, build, route, *line.split(",")))
            metadata[capture] = {"before": before, "after": cgroup.read_text()}
    args.out.with_name("cgroup.json").write_text(json.dumps(metadata, indent=2) + "\n")


if __name__ == "__main__":
    main()
